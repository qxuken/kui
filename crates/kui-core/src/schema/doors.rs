//! The verb table: one row per call an app or host makes (register a
//! resource, move focus, open a menu, size a window) with its spelling in
//! Rust, C, Odin, Node and Lua, or the reason a binding has none.
//!
//! A Rust caller uses the methods on `Ui`, `Core` and friends directly;
//! this table exists so the bindings stay in step with them and with each
//! other. Each binding's test checks its names against [`DOORS`], so a
//! verb added to one binding is a row here with its other cells, or a red
//! test. A [`Cell::No`] says once why a binding lacks a verb instead of
//! every reader re-deriving it: Lua is a guest with a view-time env,
//! Node's `Ctx` is a driver and its `KuiWindow` refuses input, C is both,
//! and Odin's doors are C's. The Odin column is checked by the Odin
//! binding's generator (packages/odin/gen), which reads this table through
//! `examples/rust/tools/schema-dump.rs`.
//!
//! ```rust
//! use kui_core::schema::{Cell, DOORS};
//!
//! let open_menu = DOORS.iter().find(|d| d.rust == "Ui::open_menu").expect("a verb");
//! assert!(matches!(open_menu.c, Cell::Is(_)));
//! ```

/// One binding's cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    /// The binding has the verb under this name: a `kui_*` function in C;
    /// a procedure of package `kui` in Odin; a method in Node, on both
    /// classes unless prefixed `Ctx.` or `KuiWindow.`, or a function the
    /// package exports when prefixed `kui.`; a function on `env` in Lua.
    /// Checked by the binding's test.
    Is(&'static str),
    /// The binding has the same thing in another form — a prop, a
    /// reading of `env`, a callback, a constructor option — and the text
    /// says which.
    As(&'static str),
    /// The binding does not have it, and this is why.
    No(&'static str),
}

/// One verb.
pub struct Door {
    /// The Rust spelling: `Ui::x` (view-time), `Core::x` (a host between
    /// frames), `SharedResources::x` (the session's registry, reached as
    /// `core.resources`), `Tokens::x` (a table), `Launcher::x` (the runner),
    /// `gpu::x` (the renderer's pieces, `kui_core::gpu`).
    pub rust: &'static str,
    pub c: Cell,
    /// A procedure in the Odin binding's package `kui` (packages/odin),
    /// checked by its generator. Odin's doors are kui.h's, so its column
    /// follows C's: the same function under its name without `kui_`, the
    /// Odin spelling of what C has another way, and `No` where C has none.
    pub odin: Cell,
    pub node: Cell,
    pub lua: Cell,
    pub doc: &'static str,
}

use Cell::{As, Is, No};

/// The reason most of Lua's column is `No`: a script's env is a *reading*
/// the host hands it for one `view`, not a handle on the host.
/// It declares a tree and answers events; what it registers, drives,
/// times or reads back is the host's.
pub const GUEST: &str = "a script is a guest in the host's frame (ADR 0067): it can register images, while the host drives, paces and reads back frames";

/// The reason for Lua's `No` on the resource rows.
const MENU_POPUPS: &str = "the runner that opens the windows places the menus: `kui_run`'s and `runWindowed`'s are kui-native's, which do";
const NO_HANDLE: &str = "the host manages this resource operation";

/// The reason for Odin's `No`: every Odin door is a kui.h function, so
/// what C has no door for, Odin has none for either - for C's reason, in
/// C's cell.
const ODIN_IS_C: &str =
    "Odin's doors are kui.h's (packages/odin): C has none, for the reason in C's cell";

/// The reason for Node's `No` on the renderer rows (not done
/// here).
const LUA_SPAN_HERE: &str = "a script runs inside the host's call with its env at hand: `env.span(name, fn)` nests where it runs, and the host's own Rust times its calls into the script with `perf::span`";
const NEVER_PAINTS: &str = "a Node host never paints: the renderer behind `KuiWindow` is the runner's, and a headless `Ctx` has none";

pub const DOORS: &[Door] = &[
    // -- Resources ---------------------------------------------------------
    Door {
        rust: "SharedResources::add_image",
        c: Is("kui_image_add"),
        odin: Is("image_add"),
        node: Is("addImage"),
        lua: Is("add_image"),
        doc: "Registers RGBA pixels and mints an id for `<image src>`.",
    },
    Door {
        rust: "Core::update_image",
        c: Is("kui_image_update"),
        odin: Is("image_update"),
        node: Is("updateImage"),
        lua: Is("update_image"),
        doc: "Replaces the pixels behind a live id, keeping the id (ADR 0025).",
    },
    Door {
        rust: "Core::remove_image",
        c: Is("kui_image_remove"),
        odin: Is("image_remove"),
        node: Is("removeImage"),
        lua: Is("remove_image"),
        doc: "Drops an image; every window's atlas lets it go (backlog AR8).",
    },
    Door {
        rust: "Core::image_pixels",
        c: Is("kui_image_pixels"),
        odin: Is("image_pixels"),
        node: No(NEVER_PAINTS),
        lua: No(NO_HANDLE),
        doc: "The pixels behind a handle, for a renderer meeting a texture quad.",
    },
    Door {
        rust: "Drawing::record",
        c: As("`kui_drawing_new`, record commands, then `kui_drawing_finish`"),
        odin: As("`drawing_new`, record commands, then `drawing_finish`"),
        node: Is("kui.drawing"),
        lua: As("`drawing(function(p) … end)`"),
        doc: "Records an immutable layer for one or more canvases. A failed command rejects the whole drawing.",
    },
    Door {
        rust: "Recorder::rounded_rect",
        c: Is("kui_draw_rect"),
        odin: Is("draw_rect"),
        node: As("`pen.rect(x, y, w, h, rgba, radius)`"),
        lua: As("`p:rect(x, y, w, h, rgba, radius)`"),
        doc: "Fills a rectangle in canvas coordinates. A zero radius gives the square corners of `Recorder::rect`.",
    },
    Door {
        rust: "Recorder::segment",
        c: Is("kui_draw_segment"),
        odin: Is("draw_segment"),
        node: As("`pen.segment(x, y, u, v, width, rgba)`"),
        lua: As("`p:segment(x, y, u, v, width, rgba)`"),
        doc: "Strokes a line between two points in the drawing.",
    },
    Door {
        rust: "Recorder::area",
        c: No("area recording is available in Rust and Lua"),
        odin: No(ODIN_IS_C),
        node: No("area recording is available in Rust and Lua"),
        lua: As("`p:area(points, baseline, color [, dx [, dy]])`"),
        doc: "Fills the area between an ordered run of points and a horizontal baseline.",
    },
    Door {
        rust: "Recorder::sprite",
        c: Is("kui_draw_sprite"),
        odin: Is("draw_sprite"),
        node: As("`pen.sprite(id, sx, sy, sw, sh, x, y, w, h)`"),
        lua: As("`p:sprite(id, sx, sy, sw, sh, x, y, w, h)`"),
        doc: "Draws a crop of a registered image at a destination rectangle.",
    },
    Door {
        rust: "Recorder::sprites",
        c: Is("kui_draw_sprites"),
        odin: Is("draw_sprites"),
        node: As("`pen.sprites(id, frames, instances)`"),
        lua: As("`p:sprites(id, frames, instances)`"),
        doc: "Records ordered sprite placements from one sheet. Flat arrays use the layout of `Recorder::sprites_flat`. Lua frame numbers start at one, all others at zero.",
    },
    Door {
        rust: "SpriteBuffer::new",
        c: Is("kui_sprite_buffer_new"),
        odin: Is("sprite_buffer_new"),
        node: Is("kui.SpriteBuffer"),
        lua: As("`sprite_buffer(frames, instances)`"),
        doc: "Creates reusable sprite geometry. `SpriteBuffer::from_flat` accepts the flat arrays used by the bindings.",
    },
    Door {
        rust: "VertexShader::new",
        c: As("`kui_vertex_shader_new` or `kui_vertex_shader_compile` for diagnostics"),
        odin: As("`vertex_shader_new` or `vertex_shader_compile` for diagnostics"),
        node: Is("kui.VertexShader"),
        lua: As("`vertex_shader(wgsl)`"),
        doc: "Validates a WGSL vertex function for a sprite buffer.",
    },
    Door {
        rust: "Recorder::buffer",
        c: Is("kui_draw_buffer"),
        odin: Is("draw_buffer"),
        node: As("`pen.buffer(id, buffer, shader, params)`"),
        lua: As("`p:buffer(id, buffer [, shader [, params]])`"),
        doc: "Places reusable sprite geometry with an optional vertex shader and up to 16 parameters.",
    },
    Door {
        rust: "Core::parse_path",
        c: Is("kui_path_parse"),
        odin: Is("path_parse"),
        node: As("`d` on `<path>` is the string; the addon hands it to this parser"),
        lua: As("`d` on `path { }` is the string; the host hands it to this parser"),
        doc: "SVG path data to the flat op form a `path` draws (ADR 0040): one parser, so every binding draws the same shape.",
    },
    Door {
        rust: "Core::add_fragment",
        c: Is("kui_fragment_add"),
        odin: Is("fragment_add"),
        node: Is("addFragment"),
        lua: Is("add_fragment"),
        doc: "Registers a WGSL function and mints an id for `<fragment src>` (ADR 0015); idempotent by source, so a Lua view or extension registers its own from `env` every frame (backlog C111).",
    },
    Door {
        rust: "Core::remove_fragment",
        c: Is("kui_fragment_remove"),
        odin: Is("fragment_remove"),
        node: Is("removeFragment"),
        lua: No(NO_HANDLE),
        doc: "Drops a fragment; the renderer drops its pipelines (backlog AR8).",
    },
    Door {
        rust: "Core::fragment_module_source",
        c: Is("kui_fragment_source"),
        odin: Is("fragment_source"),
        node: No(NEVER_PAINTS),
        lua: No(NO_HANDLE),
        doc: "The whole WGSL module behind a handle, which is what a renderer compiles.",
    },
    Door {
        rust: "Core::add_font_data",
        c: Is("kui_font_add"),
        odin: Is("font_add"),
        node: Is("addFont"),
        lua: No(NO_HANDLE),
        doc: "Registers a font's bytes and mints an id for `font`.",
    },
    Door {
        rust: "Core::add_system_font",
        c: Is("kui_font_add_system"),
        odin: Is("font_add_system"),
        node: Is("addSystemFont"),
        lua: No(NO_HANDLE),
        doc: "Registers an available family by its exact name in this session.",
    },
    Door {
        rust: "Core::load_font_file",
        c: Is("kui_font_load_file"),
        odin: Is("font_load_file"),
        node: Is("loadFontFile"),
        lua: Is("load_font_file"),
        doc: "Registers a font file by path through the host loader. Without a loader, Rust returns `None`. Its family is then drawn by name — `family = \"Name\"`, or a family token's list — as an installed one is, and listed by `system_font_families`. Lua (backlog C117) answers the family's name, or nil and why; a relative path is the script's folder's (a `kui run` app's or Kit's, the app's folder; a packed app's, its extracted folder), and the same path twice is the same font, so a view may call it every frame.",
    },
    Door {
        rust: "Core::load_fonts_dir",
        c: Is("kui_font_load_dir"),
        odin: Is("font_load_dir"),
        node: Is("loadFontsDir"),
        lua: No(NO_HANDLE),
        doc: "Registers usable faces from a directory through the host loader. Without a loader the count is zero.",
    },
    Door {
        rust: "Core::load_fonts_dir_with_families",
        c: Is("kui_font_load_dir_with_families"),
        odin: Is("font_load_dir_with_families"),
        node: Is("loadFontsDirWithFamilies"),
        lua: No(NO_HANDLE),
        doc: "Loads a directory and returns the face count and sorted, unique primary family names from this load. Collections can contribute several faces. Aliases remain available for lookup.",
    },
    Door {
        rust: "Core::reload_system_fonts",
        c: Is("kui_font_reload_system"),
        odin: Is("font_reload_system"),
        node: Is("reloadSystemFonts"),
        lua: No(GUEST),
        doc: "Refreshes the session's font catalog through the host loader. Returns the number of faces added or removed. Without a loader, as on a bare `Core::new()`, returns zero.",
    },
    Door {
        rust: "Core::set_fallback_fonts",
        c: Is("kui_font_set_fallback"),
        odin: Is("font_set_fallback"),
        node: Is("setFallbackFonts"),
        lua: No(NO_HANDLE),
        doc: "The fonts asked, in order, for a character the text's own family lacks, before the platform's fallback list (backlog F121).",
    },
    Door {
        rust: "Core::fallback_fonts",
        c: No("the list is the one the host set"),
        odin: No(ODIN_IS_C),
        node: No("the list is the one the host set"),
        lua: No(NO_HANDLE),
        doc: "The families `set_fallback_fonts` named, in order.",
    },
    Door {
        rust: "Core::remove_font",
        c: Is("kui_font_remove"),
        odin: Is("font_remove"),
        node: Is("removeFont"),
        lua: No(NO_HANDLE),
        doc: "Drops a font.",
    },
    Door {
        rust: "Core::system_font_families",
        c: Is("kui_font_families"),
        odin: Is("font_families"),
        node: Is("systemFontFamilies"),
        lua: Is("system_font_families"),
        doc: "The family names `add_system_font` accepts in this session, including fonts the app registered.",
    },
    Door {
        rust: "Core::system_fonts",
        c: Is("kui_system_fonts"),
        odin: Is("system_fonts"),
        node: Is("systemFonts"),
        lua: No(NO_HANDLE),
        doc: "The same families, each with what the font database read off its faces: `monospaced` (every face fixed-pitch), `weights`, `italic` (backlog F97) — a font picker's monospaced-first list without a file loaded or a glyph shaped.",
    },
    Door {
        rust: "Core::add_sound",
        c: Is("kui_sound_add"),
        odin: Is("sound_add"),
        node: Is("addSound"),
        lua: No(NO_HANDLE),
        doc: "Registers a sound's bytes and mints an id for `<audio src>`, `clickSound` and `play`.",
    },
    Door {
        rust: "Core::remove_sound",
        c: Is("kui_sound_remove"),
        odin: Is("sound_remove"),
        node: Is("removeSound"),
        lua: No(NO_HANDLE),
        doc: "Drops a sound.",
    },
    Door {
        rust: "Core::set_text_cache_budget",
        c: Is("kui_set_text_cache_budget"),
        odin: Is("set_text_cache_budget"),
        node: Is("setTextCacheBudget"),
        lua: No(GUEST),
        doc: "The shaped-text cache's byte budget (backlog C16).",
    },
    Door {
        rust: "Core::text_cache_bytes",
        c: Is("kui_text_cache_bytes"),
        odin: Is("text_cache_bytes"),
        node: Is("textCacheBytes"),
        lua: No(GUEST),
        doc: "What the shaped-text cache holds.",
    },
    // -- Audio -------------------------------------------------------------
    Door {
        rust: "Ui::play",
        c: Is("kui_play"),
        odin: Is("play"),
        node: Is("play"),
        lua: No(
            "a script owns no sound handle, and its env is the view's: a playback started there would start again every frame — `audio { src = id }` is the declarative form, and what a script has",
        ),
        doc: "Starts a playback of a registered sound, outside any node; answers the playback id.",
    },
    Door {
        rust: "Core::stop",
        c: Is("kui_stop"),
        odin: Is("stop"),
        node: Is("stop"),
        lua: No("as `play`: a script declares `audio { }` and stops it by not declaring it"),
        doc: "Stops a playback, with an optional fade.",
    },
    Door {
        rust: "Core::set_volume",
        c: Is("kui_set_volume"),
        odin: Is("set_volume"),
        node: Is("setVolume"),
        lua: As("`audio { volume = }` applies live"),
        doc: "A playback's volume, with an optional tween.",
    },
    Door {
        rust: "Core::pause",
        c: Is("kui_pause"),
        odin: Is("pause"),
        node: Is("pause"),
        lua: As("`audio { paused = true }` applies live"),
        doc: "Pauses a playback.",
    },
    Door {
        rust: "Core::resume",
        c: Is("kui_resume"),
        odin: Is("resume"),
        node: Is("resume"),
        lua: As("`audio { paused = false }`"),
        doc: "Resumes a paused playback.",
    },
    Door {
        rust: "Core::set_master_volume",
        c: Is("kui_set_master_volume"),
        odin: Is("set_master_volume"),
        node: Is("setMasterVolume"),
        lua: No(GUEST),
        doc: "The device's master volume, with an optional tween.",
    },
    // -- Assistive ---------------------------------------------------------
    Door {
        rust: "Ui::announce",
        c: Is("kui_announce"),
        odin: Is("announce"),
        node: Is("announce"),
        lua: Is("announce"),
        doc: "Says something once with no node behind it (ADR 0001).",
    },
    Door {
        rust: "Core::take_announcements",
        c: Is("kui_take_announcements"),
        odin: Is("take_announcements"),
        node: Is("Ctx.announcements"),
        lua: No(GUEST),
        doc: "Drains what was announced, for a host bridging assistive technology; a `KuiWindow`'s bridge is the runner's.",
    },
    Door {
        rust: "Core::access_tree",
        c: Is("kui_access_tree"),
        odin: Is("access_tree"),
        node: Is("accessTree"),
        lua: No(GUEST),
        doc: "The access tree of the last finished frame (ADR 0001).",
    },
    // -- Focus -------------------------------------------------------------
    Door {
        rust: "Ui::focus",
        c: Is("kui_focus"),
        odin: Is("focus"),
        node: Is("focus"),
        lua: Is("set_focus"),
        doc: "Moves focus to a node now; an app's move stands over a modal's restore (backlog AR17). `keyFocus` is the declarative, edge-triggered form.",
    },
    Door {
        rust: "Ui::blur",
        c: As("`kui_focus(ctx, 0)`"),
        odin: As("`focus(ui, 0)`"),
        node: Is("blur"),
        lua: Is("blur"),
        doc: "Drops focus.",
    },
    Door {
        rust: "Ui::focus_next",
        c: Is("kui_focus_next"),
        odin: Is("focus_next"),
        node: Is("focusNext"),
        lua: Is("focus_next"),
        doc: "Steps the Tab ring forward (ADR 0002).",
    },
    Door {
        rust: "Ui::focus_prev",
        c: As("`kui_focus_next(ctx, false)`"),
        odin: As("`focus_next(ui, false)`"),
        node: Is("focusPrev"),
        lua: Is("focus_prev"),
        doc: "Steps the Tab ring backward.",
    },
    Door {
        rust: "Ui::focus_region",
        c: Is("kui_focus_region"),
        odin: Is("focus_region"),
        node: Is("focusRegion"),
        lua: Is("focus_region"),
        doc: "Enters a `focusRegion`'s ring, or leaves it for the main one (ADR 0022).",
    },
    Door {
        rust: "Ui::focus_item",
        c: Is("kui_focus_item"),
        odin: Is("focus_item"),
        node: Is("focusItem"),
        lua: Is("focus_item"),
        doc: "Focuses item `index` of a list, table or other composite, named by its key (backlog C125): the item opened with that data `index` — a row a windowed composite did not build is scrolled to and landed on the frame that builds it, an index past `rowCount` being the last row — else, where items carry no index, the item at that place. Lands when the frame ends, so a view may name the composite it is declaring. A focused item that vanishes hands focus to the item now at its place on its own; this names one.",
    },
    Door {
        rust: "Ui::region",
        c: Is("kui_region"),
        odin: Is("region"),
        node: Is("region"),
        lua: As("`env.region`, a reading"),
        doc: "The region in effect.",
    },
    Door {
        rust: "Ui::focused",
        c: Is("kui_focused"),
        odin: Is("focused"),
        node: Is("focused"),
        lua: As("`env.focus`, a reading"),
        doc: "The focused node's key.",
    },
    Door {
        rust: "Ui::is_focused",
        c: Is("kui_is_focused"),
        odin: Is("is_focused"),
        node: Is("isFocused"),
        lua: Is("is_focused"),
        doc: "Whether a node has focus.",
    },
    Door {
        rust: "Ui::focus_visible",
        c: Is("kui_focus_visible"),
        odin: Is("focus_visible"),
        node: Is("focusVisible"),
        lua: As("`env.focus_visible`, a reading"),
        doc: "Whether focus came from the keyboard and the ring should show.",
    },
    Door {
        rust: "Core::answer_typeahead",
        c: Is("kui_answer_typeahead"),
        odin: Is("answer_typeahead"),
        node: Is("answerTypeahead"),
        lua: Is("answer_typeahead"),
        doc: "The app's answer to a `typeahead` event (ADR 0070): the data index of the row its search names, which the core reaches for in the composite that asked — landing on it, or scrolling to it and landing the frame that builds it. False when that composite asked nothing, or focus has left it.",
    },
    Door {
        rust: "Ui::set_rules_appearance",
        c: Is("kui_set_rules_appearance"),
        odin: Is("set_rules_appearance"),
        node: Is("setRulesAppearance"),
        lua: Is("set_rules_appearance"),
        doc: "Sets the appearance the caller's `dark` / `light` conditions read in place of the palette's (backlog C113): an add-on holding its own look light or dark — Kit's `settings.appearance` — has its `when` entries agree with its colours. Per origin, kept until set again; unknown (C 0, Lua and Node nil) gives the palette's back.",
    },
    Door {
        rust: "Ui::platform",
        c: Is("kui_platform"),
        odin: Is("platform"),
        node: As("`env().platform`, a reading"),
        lua: As("`env.platform`, a reading"),
        doc: "The platform the app runs on (backlog C116): macOS, Windows, Linux or Other (`\"macos\"` / `\"windows\"` / `\"linux\"` / `\"other\"` in Lua and Node, a `KUI_PLATFORM_*` in C), the fact a `when` entry's `platform` condition reads, so a script following a platform's convention and a rule following it agree.",
    },
    Door {
        rust: "Core::set_platform",
        c: No("the platform is the build's; a test that fakes another is a Rust test"),
        odin: No(ODIN_IS_C),
        node: No("the platform is the build's; a test that fakes another is a Rust test"),
        lua: No(GUEST),
        doc: "Says the core runs on another platform than the build's (backlog C116): a test of one platform's convention on another machine, or a headless run pinned to another platform's look (`Launcher::platform`, `kui run --platform`, backlog F220). The `platform` conditions and the env reading follow, and so does every choice the core makes by platform: a drawn menu's shortcut labels, the primary modifier, the editing keys' modifiers, glyph hinting and the titlebar's caption height.",
    },
    Door {
        rust: "Ui::tab_moves_focus",
        c: Is("kui_tab_moves_focus"),
        odin: Is("tab_moves_focus"),
        node: Is("tabMovesFocus"),
        lua: As("`env.tab_moves_focus`, a reading"),
        doc: "Whether the window's \"Tab moves focus\" toggle is on (backlog C99): a multiline editor whose Tab would type walks the ring instead. Ctrl+M flips it in such an editor (Ctrl+Shift+M on macOS); what a status label reads.",
    },
    Door {
        rust: "Ui::key_of",
        c: Is("kui_key_of"),
        odin: Is("key_of"),
        node: Is("keyOf"),
        lua: As("every query and verb takes the label itself (`key_query`)"),
        doc: "The key a key label names this frame: the name the view opened the node under, not the one a reader hears.",
    },
    Door {
        rust: "Core::key_named",
        c: Is("kui_key_named"),
        odin: Is("key_named"),
        node: Is("keyNamed"),
        lua: No(GUEST),
        doc: "The key of the first node a reader hears named so in the last frame: a test presses the button named Like.",
    },
    Door {
        rust: "Core::label_of",
        c: Is("kui_label_of"),
        odin: Is("label_of"),
        node: Is("labelOf"),
        lua: Is("label_of"),
        doc: "The label a key was opened under, in the frame being built and then the last one; none for an auto-keyed node. The reverse of `key_of`.",
    },
    Door {
        rust: "Ui::caret_visible",
        c: Is("kui_caret_visible"),
        odin: Is("caret_visible"),
        node: Is("caretVisible"),
        lua: As("`env.caret_visible`, a reading"),
        doc: "The blink phase a custom editor draws its caret on.",
    },
    Door {
        rust: "Core::set_caret_visible",
        c: Is("kui_set_caret_visible"),
        odin: Is("set_caret_visible"),
        node: Is("setCaretVisible"),
        lua: No(GUEST),
        doc: "The host's blink clock writes the phase.",
    },
    Door {
        rust: "Core::has_caret",
        c: Is("kui_has_caret"),
        odin: Is("has_caret"),
        node: Is("hasCaret"),
        lua: No(GUEST),
        doc: "Whether anything focused draws a caret to blink — a `caretSolid` line's is not one — which arms a host's blink clock.",
    },
    Door {
        rust: "Core::caret_stamp",
        c: Is("kui_caret_stamp"),
        odin: Is("caret_stamp"),
        node: As(
            "the loop in `index.js` runs the blink from `nextDeadlineMs`; a headless `Ctx` never blinks",
        ),
        lua: No(GUEST),
        doc: "Changes when the caret moves or focus does, which re-arms the clock solid.",
    },
    // -- Queries -----------------------------------------------------------
    Door {
        rust: "Ui::is_hovered",
        c: Is("kui_is_hovered"),
        odin: Is("is_hovered"),
        node: Is("isHovered"),
        lua: Is("is_hovered"),
        doc: "Whether the pointer is over a node.",
    },
    Door {
        rust: "Ui::is_pressed",
        c: Is("kui_is_pressed"),
        odin: Is("is_pressed"),
        node: Is("isPressed"),
        lua: Is("is_pressed"),
        doc: "Whether a press started on a node and the pointer is still over it.",
    },
    Door {
        rust: "Ui::is_drop_target",
        c: Is("kui_is_drop_target"),
        odin: Is("is_drop_target"),
        node: Is("isDropTarget"),
        lua: Is("is_drop_target"),
        doc: "Whether files dragged in from the OS are over a node (ADR 0031) — for drop-dependent layout; the colour is `drop_bg`.",
    },
    Door {
        rust: "Core::drop_target",
        c: Is("kui_drop_target"),
        odin: Is("drop_target"),
        node: Is("dropTarget"),
        lua: Is("drop_target"),
        doc: "The drop zone the dragged files are over, if any — what a driver answers the OS with, and what a test reads to say a zone was found (ADR 0031, decision 5).",
    },
    Door {
        rust: "Ui::is_group_hovered",
        c: Is("kui_is_group_hovered"),
        odin: Is("is_group_hovered"),
        node: Is("isGroupHovered"),
        lua: Is("is_group_hovered"),
        doc: "Whether any member of a hover group is hovered: Rust takes the id (`NodeSpec::hover_group_id`), every binding the `hoverGroup` name. `hoverBg` on a member paints it without asking.",
    },
    Door {
        rust: "Ui::is_group_pressed",
        c: Is("kui_is_group_pressed"),
        odin: Is("is_group_pressed"),
        node: Is("isGroupPressed"),
        lua: Is("is_group_pressed"),
        doc: "Whether any member of a hover group holds a press (backlog C92), by id in Rust and by name elsewhere: what a widget drawn from several pieces styles its pressed state from; `pressedBg` on a member paints it without asking.",
    },
    Door {
        rust: "Core::cursor",
        c: No("the pointer's position is the driver's own fact — it injected it"),
        odin: No(ODIN_IS_C),
        node: No("the same reason as C's"),
        lua: No("the same reason as C's, one step removed"),
        doc: "Where the pointer is, in logical viewport px.",
    },
    Door {
        rust: "Core::cursor_shape",
        c: Is("kui_cursor_shape"),
        odin: Is("cursor_shape"),
        node: Is("cursorShape"),
        lua: No(GUEST),
        doc: "The pointer shape the frame asks for, which the host sets on its window.",
    },
    Door {
        rust: "Ui::layout_of",
        c: Is("kui_layout_of"),
        odin: Is("layout_of"),
        node: Is("layoutOf"),
        lua: Is("layout_of"),
        doc: "Where layout put a node last frame (backlog C26).",
    },
    Door {
        rust: "Ui::pointer_in",
        c: Is("kui_pointer_in"),
        odin: Is("pointer_in"),
        node: Is("pointerIn"),
        lua: Is("pointer_in"),
        doc: "Where the pointer is over a node, from its top-left, and the node's size (backlog C119).",
    },
    Door {
        rust: "Ui::scroll_offset",
        c: Is("kui_scroll_offset"),
        odin: Is("scroll_offset"),
        node: Is("scrollOffset"),
        lua: Is("scroll_offset"),
        doc: "A scrolling node's offset.",
    },
    Door {
        rust: "Ui::scroll_geometry",
        c: Is("kui_scroll_geometry"),
        odin: Is("scroll_geometry"),
        node: Is("scrollGeometry"),
        lua: Is("scroll_geometry"),
        doc: "A scrolling node's viewport and content sizes.",
    },
    Door {
        rust: "Ui::set_scroll",
        c: Is("kui_set_scroll"),
        odin: Is("set_scroll"),
        node: Is("setScroll"),
        lua: Is("set_scroll"),
        doc: "Scrolls a node to an offset.",
    },
    Door {
        rust: "Ui::shift_scroll",
        c: Is("kui_shift_scroll"),
        odin: Is("shift_scroll"),
        node: Is("shiftScroll"),
        lua: Is("shift_scroll"),
        doc: "Moves a node's scroll by content that moved under it, with no ease: a variable-height list's anchor (backlog C46).",
    },
    Door {
        rust: "Ui::edge_scroll",
        c: Is("kui_edge_scroll"),
        odin: Is("edge_scroll"),
        node: Is("edgeScroll"),
        lua: Is("edge_scroll"),
        doc: "Scrolls a node for a drag the app holds with the pointer in the edge zone inside a rect, by the edge scroll's feel — on an axis it cannot move, the container around it, as the wheel chains, unless one says `overscroll: contain`; returns what moved and asks for the next frame while it moves (ADR 0029).",
    },
    Door {
        rust: "Ui::reveal",
        c: Is("kui_reveal"),
        odin: Is("reveal"),
        node: Is("reveal"),
        lua: Is("reveal"),
        doc: "Scrolls whatever encloses a node until it is in view.",
    },
    Door {
        rust: "Ui::text_hit",
        c: Is("kui_text_hit"),
        odin: Is("text_hit"),
        node: Is("textHit"),
        lua: Is("text_hit"),
        doc: "The byte and line under a point in a node's text (backlog C18).",
    },
    Door {
        rust: "Ui::caret_rect",
        c: Is("kui_caret_rect"),
        odin: Is("caret_rect"),
        node: Is("caretRect"),
        lua: Is("caret_rect"),
        doc: "The caret rect for a byte offset in a node's text.",
    },
    Door {
        rust: "Core::ime_rect",
        c: Is("kui_ime_rect"),
        odin: Is("ime_rect"),
        node: Is("imeRect"),
        lua: No(GUEST),
        doc: "Where the OS candidate window goes, which the host hands to the platform (backlog C17).",
    },
    Door {
        rust: "Ui::measure_text",
        c: Is("kui_measure_text"),
        odin: Is("measure_text"),
        node: Is("measureText"),
        lua: Is("measure_text"),
        doc: "Shapes text in a style at a width and answers its size and line count.",
    },
    Door {
        rust: "Ui::measure_rich_text",
        c: Is("kui_measure_rich_text"),
        odin: Is("measure_rich_text"),
        node: As("`measureText` takes spans too"),
        lua: As("`measure_text` takes spans too"),
        doc: "The same for spans, shaped as one paragraph.",
    },
    Door {
        rust: "Ui::caret_in_text",
        c: Is("kui_caret_in_text"),
        odin: Is("caret_in_text"),
        node: Is("caretInText"),
        lua: Is("caret_in_text"),
        doc: "Where a byte lands in a text wrapped at a width, before any node drew it: a caret on the frame its text is new (backlog F171).",
    },
    Door {
        rust: "Ui::caret_in_rich_text",
        c: Is("kui_caret_in_rich_text"),
        odin: Is("caret_in_rich_text"),
        node: As("`caretInText` takes spans too"),
        lua: As("`caret_in_text` takes spans too"),
        doc: "The same for spans, shaped as one paragraph.",
    },
    Door {
        rust: "Ui::edit_text",
        c: Is("kui_edit_text"),
        odin: Is("edit_text"),
        node: Is("editText"),
        lua: Is("edit_text"),
        doc: "An editor's text, by key or by label.",
    },
    Door {
        rust: "Ui::set_edit_text",
        c: Is("kui_edit_set_text"),
        odin: Is("edit_set_text"),
        node: Is("setEditText"),
        lua: Is("set_edit_text"),
        doc: "Replaces an editor's text, caret at the end.",
    },
    Door {
        rust: "Ui::set_edit_text_by_label",
        c: Is("kui_edit_set_text_label"),
        odin: Is("edit_set_text_label"),
        node: As("`setEditText` takes the label too"),
        lua: As("`set_edit_text` takes the label too"),
        doc: "The same by the label an editor's `key` declares, which reaches one the frame is about to declare (backlog AR26).",
    },
    Door {
        rust: "Core::animating",
        c: Is("kui_animating"),
        odin: Is("animating"),
        node: Is("animating"),
        lua: No(GUEST),
        doc: "Whether the last frame left a transition mid-flight, so the host draws another without waiting for input.",
    },
    Door {
        rust: "Core::owed",
        c: Is("kui_owed"),
        odin: Is("owed"),
        node: Is("owed"),
        lua: No(GUEST),
        doc: "The same by kind — a finite transition, a keyframe cycle, a departing ghost, a requested frame, an autoscroll — so a test can wait for the transitions to run out under a cycle that never ends; Node's loop has `quiet()` for that wait (backlog F64).",
    },
    Door {
        rust: "Core::set_frame_trace",
        c: Is("kui_set_frame_trace"),
        odin: Is("set_frame_trace"),
        node: Is("setFrameTrace"),
        lua: No(GUEST),
        doc: "Turns on the trace of why frames run: who holds an owed frame, and whether a frame changed what is drawn (backlog F111).",
    },
    Door {
        rust: "Core::frame_cause",
        c: Is("kui_frame_cause"),
        odin: Is("frame_cause"),
        node: Is("frameCause"),
        lua: No(GUEST),
        doc: "Why the frame being built runs: the input it answers by kind, what the driver noted, and `owed` after a frame that owed one (backlog F111).",
    },
    Door {
        rust: "Core::begin_frame_cause",
        c: No(
            "a C host's view runs between `kui_frame_begin` and `kui_frame_finish`, inside the frame it builds, so it reads that frame already",
        ),
        odin: No(ODIN_IS_C),
        node: Is("Ctx.beginFrameCause"),
        lua: No(GUEST),
        doc: "Starts the next frame's record ahead of its `begin_frame`, for a driver whose view runs before the frame it is for — Node's loop — so `frame_cause` and `owed_by` read from the view answer that frame (backlog RG81).",
    },
    Door {
        rust: "Core::note_frame_cause",
        c: Is("kui_note_frame_cause"),
        odin: Is("note_frame_cause"),
        node: No(
            "the drivers that note a reason are kui-native's, which a `KuiWindow` runs on; a `Ctx` driven by hand has nothing but the input the core already records",
        ),
        lua: No(GUEST),
        doc: "A driver adds a reason the core cannot see — a wake, a resize, a blink, a retry — to the next frame's (backlog F111).",
    },
    Door {
        rust: "Core::reframe",
        c: No(
            "a C host builds its frames by hand, so whether the view it skips read nothing that moved is the host's to know; kui-native's drivers ask their `App::view_state` and every extension's `root_state`",
        ),
        odin: No(ODIN_IS_C),
        node: As("automatic for `KuiWindow` while its retained trees and event revision hold"),
        lua: No(GUEST),
        doc: "Builds the frame about to begin from the last tree, its cycles and transitions sampled again, when only an animation of the core's own asks for it and nothing the last build read has moved (backlog C138).",
    },
    Door {
        rust: "Core::owed_by",
        c: No(
            "lists of named holders are strings the library would own across calls, an [out-array] struct and an ABI bump for a reading that is a debugging aid; a C host reads the kinds from `kui_owed`",
        ),
        odin: No(ODIN_IS_C),
        node: Is("owedBy"),
        lua: No(GUEST),
        doc: "Who holds the frame the last one left owed: `owed` with the nodes, slots and calling lines named (backlog F111).",
    },
    Door {
        rust: "Core::frame_unchanged",
        c: Is("kui_frame_unchanged"),
        odin: Is("frame_unchanged"),
        node: Is("frameUnchanged"),
        lua: No(GUEST),
        doc: "Whether the last finished frame drew exactly what the one before drew, traced (backlog F111).",
    },
    Door {
        rust: "gpu::shader",
        c: Is("kui_renderer_wgsl"),
        odin: Is("renderer_wgsl"),
        node: No(NEVER_PAINTS),
        lua: No(GUEST),
        doc: "The WGSL that draws the display list, with or without dual-source blending: what kui-wgpu compiles, for a host with its own device (backlog F234).",
    },
    Door {
        rust: "gpu::instance_stride",
        c: Is("kui_instance_stride"),
        odin: Is("instance_stride"),
        node: No(NEVER_PAINTS),
        lua: No(GUEST),
        doc: "The bytes one packed instance takes: the vertex buffer's stride (backlog F234).",
    },
    Door {
        rust: "gpu::instance_attributes",
        c: Is("kui_instance_attributes"),
        odin: Is("instance_attributes"),
        node: No(NEVER_PAINTS),
        lua: No(GUEST),
        doc: "Each instance attribute's shader location, float count and byte offset: a pipeline built from these follows a later library's layout (backlog F234).",
    },
    Door {
        rust: "gpu::instance_of",
        c: Is("kui_pack_instances"),
        odin: Is("pack_instances"),
        node: No(NEVER_PAINTS),
        lua: No(GUEST),
        doc: "The finished frame's quads as the shader's instances, packed into the host's buffer (backlog F234).",
    },
    Door {
        rust: "Core::new_in",
        c: Is("kui_ctx_new_in"),
        odin: Is("new_ui_in"),
        node: Is("Ctx.sibling"),
        lua: No(GUEST),
        doc: "A context in another's session (backlog F237): the same registered fonts, images and sounds and the same shaping caches, so several HUDs or islands load and shape nothing twice; tree, focus, events and glyph atlas are its own. One thread's, as the first is. Node's `KuiWindow`s share theirs through the runner already.",
    },
    Door {
        rust: "Core::hit",
        c: Is("kui_hit"),
        odin: Is("hit"),
        node: Is("Ctx.hit"),
        lua: No(GUEST),
        doc: "The topmost node at a point that blocks a host's world — a node kui takes the pointer on, or a box that paints unless it says `hostHit: pass`, or one that says `hostHit: block` — as of the last finished frame; none for the world (backlog F233). For a game, a map or a 3D view drawing the UI over a world of its own. Node's `KuiWindow` has no world under it. The painted boxes are recorded only once something asks: C's, Odin's and Node's contexts from their creation, a Rust `Core` from its first ask (which owes the frame that records them) or `Core::arm_host_hit`.",
    },
    Door {
        rust: "Core::pointer_wants",
        c: Is("kui_pointer_wants"),
        odin: Is("pointer_wants"),
        node: Is("Ctx.pointerWants"),
        lua: No(GUEST),
        doc: "Whether the pointer is the UI's now: over a node `hit` answers for, held by something kui started (a press, a drag, a slider, a selection), or anywhere while a menu is open or a modal is in effect — Dear ImGui's `WantCaptureMouse` (backlog F233).",
    },
    Door {
        rust: "Core::keyboard_wants",
        c: Is("kui_keyboard_wants"),
        odin: Is("keyboard_wants"),
        node: Is("Ctx.keyboardWants"),
        lua: No(GUEST),
        doc: "Whether the keyboard is the UI's now: an editor has focus, the focused node is a key sink, or a menu is open — Dear ImGui's `WantCaptureKeyboard` (backlog F233).",
    },
    Door {
        rust: "Ui::request_frame",
        c: As("`animate` on a node, and `kui_animating` for the driver to read"),
        odin: As("`animate` on a node, and `animating` for the driver to read"),
        node: As("the same form as C's"),
        lua: As("the same form as C's"),
        doc: "Asks for a frame after this one; the driver paces off `animating()`.",
    },
    Door {
        rust: "Ui::modifiers",
        c: No(
            "the held modifiers ride on every key and pointer event's `mods`; the reader is what the built-in editor's Shift-drag asks, inside the core",
        ),
        odin: No(ODIN_IS_C),
        node: No("the same reason as C's"),
        lua: No("the same reason as C's"),
        doc: "The modifier keys held now.",
    },
    // -- Selection ---------------------------------------------------------
    Door {
        rust: "Ui::selection_text",
        c: Is("kui_selection_text"),
        odin: Is("selection_text"),
        node: Is("selectionText"),
        lua: Is("selection_text"),
        doc: "The window's selected text — a scope's, a grid's or the focused editor's.",
    },
    Door {
        rust: "Ui::selection_html",
        c: Is("kui_selection_html"),
        odin: Is("selection_html"),
        node: Is("selectionHtml"),
        lua: Is("selection_html"),
        doc: "The same with the formatting the text declared.",
    },
    Door {
        rust: "Ui::selection_ends",
        c: Is("kui_selection_ends"),
        odin: Is("selection_ends"),
        node: Is("selectionEnds"),
        lua: Is("selection_ends"),
        doc: "A text selection's anchor and focus as row indices and bytes (ADR 0029).",
    },
    Door {
        rust: "Ui::cell_selection",
        c: Is("kui_cell_selection"),
        odin: Is("cell_selection"),
        node: Is("cellSelection"),
        lua: Is("cell_selection"),
        doc: "A `cells` grid's selection: its ends as absolute lines and columns, and whether it is a block (ADR 0017 §4).",
    },
    Door {
        rust: "Ui::select_all_in",
        c: Is("kui_select_all_in"),
        odin: Is("select_all_in"),
        node: Is("selectAllIn"),
        lua: Is("select_all_in"),
        doc: "Select All, scoped to a `selectable` node or a grid.",
    },
    Door {
        rust: "Ui::clear_selection",
        c: Is("kui_clear_selection"),
        odin: Is("clear_selection"),
        node: Is("clearSelection"),
        lua: Is("clear_selection"),
        doc: "Drops the window's selection.",
    },
    Door {
        rust: "Ui::request_copy",
        c: Is("kui_request_copy"),
        odin: Is("request_copy"),
        node: Is("requestCopy"),
        lua: Is("request_copy"),
        doc: "Asks for the selection as a copy, which may come back as a `selectionrange` question.",
    },
    Door {
        rust: "Ui::answer_selection_range",
        c: Is("kui_answer_selection_range"),
        odin: Is("answer_selection_range"),
        node: Is("answerSelectionRange"),
        lua: Is("answer_selection_range"),
        doc: "The app's answer to that question.",
    },
    Door {
        rust: "Ui::set_clipboard",
        c: Is("kui_set_clipboard"),
        odin: Is("set_clipboard"),
        node: Is("setClipboard"),
        lua: Is("set_clipboard"),
        doc: "A key sink's own Ctrl-C: posts a clipboard action for the host (backlog C33).",
    },
    Door {
        rust: "Ui::set_clipboard_secret",
        c: Is("kui_set_clipboard_secret"),
        odin: Is("set_clipboard_secret"),
        node: Is("setClipboardSecret"),
        lua: Is("set_clipboard_secret"),
        doc: "Posts a secret for the clipboard, which the host writes marked concealed and transient the way a password manager does, so no clipboard manager shows or keeps it (backlog F84).",
    },
    Door {
        rust: "Ui::set_clipboard_files",
        c: Is("kui_set_clipboard_files"),
        odin: Is("set_clipboard_files"),
        node: Is("setClipboardFiles"),
        lua: Is("set_clipboard_files"),
        doc: "Posts files for the clipboard, which the host writes as the platform's file list — CF_HDROP, file URLs, text/uri-list — so they paste into a file manager or a mail as the files: \"Copy file\" (backlog F247).",
    },
    Door {
        rust: "Ui::set_clipboard_image",
        c: Is("kui_set_clipboard_image"),
        odin: Is("set_clipboard_image"),
        node: Is("setClipboardImage"),
        lua: No("clipboard image writes are host-only"),
        doc: "Posts a picture for the clipboard — straight RGBA, a capture or a decoded image — which the host writes as the platform's image type: \"Copy image\" (ADR 0055).",
    },
    Door {
        rust: "Ui::request_paste",
        c: Is("kui_request_paste"),
        odin: Is("request_paste"),
        node: Is("requestPaste"),
        lua: Is("request_paste"),
        doc: "A key sink's own Ctrl-V: the clipboard comes back as a commit, marked `concealed` / `transient` when the pasteboard said so (backlog F84). One ask at a time — a second while one is unanswered is dropped.",
    },
    Door {
        rust: "Ui::awaiting_paste",
        c: Is("kui_awaiting_paste"),
        odin: Is("awaiting_paste"),
        node: Is("awaitingPaste"),
        lua: Is("awaiting_paste"),
        doc: "Whether a paste asked for is still unanswered (backlog AR34).",
    },
    Door {
        rust: "Ui::request_files",
        c: Is("kui_request_files"),
        odin: Is("request_files"),
        node: Is("requestFiles"),
        lua: Is("request_files"),
        doc: "Asks for the platform's Open, Save or folder dialog; the answer is a `files` event to whoever asked. One at a time — a second while one is out is dropped (backlog C51).",
    },
    Door {
        rust: "Ui::awaiting_files",
        c: Is("kui_awaiting_files"),
        odin: Is("awaiting_files"),
        node: Is("awaitingFiles"),
        lua: Is("awaiting_files"),
        doc: "Whether a file dialog asked for is still unanswered.",
    },
    Door {
        rust: "Core::take_file_requests",
        c: As("`kui_take_file_request`, then `kui_file_request_filter` per filter"),
        odin: As("`take_file_request`, then `file_request_filter` per filter"),
        node: Is("takeFileRequests"),
        lua: No(GUEST),
        doc: "Drains the dialog asked for, for a host that shows it itself; the runner does. The answer goes back as input (`Ctx.answerFiles`, `kui_input_files`).",
    },
    Door {
        rust: "Core::set_lookup_available",
        c: Is("kui_set_lookup_available"),
        odin: Is("set_lookup_available"),
        node: Is("setLookupAvailable"),
        lua: No(GUEST),
        doc: "Whether the host can show the platform's definition panel, which decides whether Look Up is offered.",
    },
    // -- Menus -------------------------------------------------------------
    Door {
        rust: "Ui::open_menu",
        c: Is("kui_open_menu"),
        odin: Is("open_menu"),
        node: Is("openMenu"),
        lua: Is("open_menu"),
        doc: "Opens a context menu on a node at a point.",
    },
    Door {
        rust: "Ui::close_menu",
        c: Is("kui_close_menu"),
        odin: Is("close_menu"),
        node: Is("closeMenu"),
        lua: Is("close_menu"),
        doc: "Closes it.",
    },
    Door {
        rust: "Core::take_menu_actions",
        c: Is("kui_take_menu_action"),
        odin: Is("take_menu_action"),
        node: Is("takeMenuActions"),
        lua: As(
            "a chosen row comes back as a `menu` event on the node; the clipboard actions are the host's",
        ),
        doc: "Drains what a menu (or a chord, or the standard bar) asked of the host: a clipboard write, a paste, a Look Up.",
    },
    Door {
        rust: "Core::menu",
        c: As(
            "`kui_menu_item_count` / `kui_menu_item`, one row at a time, and a submenu's by path with `kui_menu_submenu_count` / `kui_menu_item_path`",
        ),
        odin: As(
            "`menu_item_count` / `menu_item`, one row at a time, and a submenu's by path with `menu_submenu_count` / `menu_item_path`",
        ),
        node: Is("menu"),
        lua: No(GUEST),
        doc: "The open menu, for a host showing it natively.",
    },
    Door {
        rust: "Core::set_native_menus",
        c: Is("kui_set_native_menus"),
        odin: Is("set_native_menus"),
        node: Is("setNativeMenus"),
        lua: No(GUEST),
        doc: "Whether the host shows menus itself; the core then draws none.",
    },
    Door {
        rust: "Core::activate_menu_item",
        c: Is("kui_activate_menu_item"),
        odin: Is("activate_menu_item"),
        node: Is("activateMenuItem"),
        lua: No(GUEST),
        doc: "Reports that the host's own menu chose a row; a row that cannot be chosen (disabled, a separator) is refused and the menu stays open.",
    },
    Door {
        rust: "Core::activate_menu_path",
        c: Is("kui_activate_menu_path"),
        odin: Is("activate_menu_path"),
        node: Is("activateMenuPath"),
        lua: No(GUEST),
        doc: "`activate_menu_item` for a row inside a submenu, by its path through the rows' submenus (backlog F128); a row that opens a submenu is refused.",
    },
    Door {
        rust: "Menu::max_size",
        c: Is("kui_open_menu_with"),
        odin: Is("open_menu_with"),
        node: As("`openMenu`'s fifth argument, `{maxWidth, maxHeight}`"),
        lua: As("`open_menu`'s fifth argument, `{ max_width =, max_height = }`"),
        doc: "Holds a context menu and its submenus to a size: a row wider is ellipsized, a menu taller scrolls; an axis left out is the room's (backlog F210).",
    },
    Door {
        rust: "Menu::in_window",
        c: As("`KUI_MENU_IN_WINDOW` in `kui_open_menu_with`'s flags"),
        odin: As("`MENU_IN_WINDOW` in `open_menu_with`'s flags"),
        node: As("`openMenu`'s fifth argument, `{inWindow: true}`"),
        lua: As("`open_menu`'s fifth argument, `{ in_window = true }`"),
        doc: "Keeps a context menu drawn in the window where the runner would show one that does not fit in a popup window of its own (backlog F210).",
    },
    Door {
        rust: "Core::set_menu_popups",
        c: No(MENU_POPUPS),
        odin: No(ODIN_IS_C),
        node: No(MENU_POPUPS),
        lua: No(GUEST),
        doc: "Whether the host shows a context menu that does not fit the window in a popup window of its own; a menu then waits, drawn nowhere, until `set_menu_in_popup` says where (backlog F210).",
    },
    Door {
        rust: "Core::set_menu_in_popup",
        c: No(MENU_POPUPS),
        odin: No(ODIN_IS_C),
        node: No(MENU_POPUPS),
        lua: No(GUEST),
        doc: "Where the open menu goes: in the host's popup window, the core keeping it and drawing none of it, or in the window (backlog F210).",
    },
    Door {
        rust: "Core::open_menu_popup",
        c: No(MENU_POPUPS),
        odin: No(ODIN_IS_C),
        node: No(MENU_POPUPS),
        lua: No(GUEST),
        doc: "Makes a core a menu's popup window: its frame is the rows and nothing else, and a row chosen, Escape and the Left arrow are said back (`take_menu_popup_answer`) rather than performed; a submenu's row is `menu_popup_submenu` (backlog F210).",
    },
    Door {
        rust: "Core::menu_bar",
        c: As(
            "`kui_menu_bar_menu_count` / `kui_menu_bar_menu` / `kui_menu_bar_item`, one row at a time, and a submenu's by path with `kui_menu_bar_submenu_count` / `kui_menu_bar_item_path`; whether it keeps the standard menus with `kui_menu_bar_has_standard_menus`",
        ),
        odin: As(
            "`menu_bar_menu_count` / `menu_bar_menu` / `menu_bar_item`, one row at a time, and a submenu's by path with `menu_bar_submenu_count` / `menu_bar_item_path`; whether it keeps the standard menus with `menu_bar_has_standard_menus`",
        ),
        node: Is("menuBar"),
        lua: No(GUEST),
        doc: "The declared menu bar, for a host handing it to the OS.",
    },
    Door {
        rust: "Core::set_native_menu_bar",
        c: Is("kui_set_native_menu_bar"),
        odin: Is("set_native_menu_bar"),
        node: Is("setNativeMenuBar"),
        lua: No(GUEST),
        doc: "Whether the host owns the bar; the core then draws no strip.",
    },
    Door {
        rust: "Core::activate_menu_bar_item",
        c: Is("kui_activate_menu_bar_item"),
        odin: Is("activate_menu_bar_item"),
        node: Is("activateMenuBarItem"),
        lua: No(GUEST),
        doc: "Reports that the OS bar chose a row.",
    },
    Door {
        rust: "Core::activate_menu_bar_path",
        c: Is("kui_activate_menu_bar_path"),
        odin: Is("activate_menu_bar_path"),
        node: Is("activateMenuBarPath"),
        lua: No(GUEST),
        doc: "`activate_menu_bar_item` for a row inside a submenu, by its path (backlog F128).",
    },
    // -- Windows -----------------------------------------------------------
    Door {
        rust: "Ui::window",
        c: Is("kui_window_declare"),
        odin: Is("window_declare"),
        node: As("the root's `windows` prop"),
        lua: As("the root's `windows` field"),
        doc: "Declares that a named window exists this frame (ADR 0003 step 3).",
    },
    Door {
        rust: "Ui::window_with",
        c: Is("kui_window_declare_with"),
        odin: Is("window_declare_with"),
        node: As("a `windows` entry's `onWindow` / `onDismiss`"),
        lua: As("a `windows` entry's `on_window` / `on_dismiss`"),
        doc: "Declares a window with the messages its opening, closing and a popup's dismissal arrive as (ADR 0048).",
    },
    Door {
        rust: "Core::windows",
        c: As("the ids arrive on `KUI_CMD_OPEN`; a host keeps the list it opened"),
        odin: As(
            "the ids arrive on `take_window_command`'s `.Open`; a host keeps the list it opened",
        ),
        node: Is("windows"),
        lua: No(GUEST),
        doc: "The names of the windows open now.",
    },
    Door {
        rust: "Ui::window_name",
        c: Is("kui_ctx_window_name"),
        odin: Is("ctx_window_name"),
        node: Is("windowName"),
        lua: Is("window_name"),
        doc: "The name of the window this context draws.",
    },
    Door {
        rust: "Ui::set_window_size",
        c: Is("kui_set_window_size"),
        odin: Is("set_window_size"),
        node: Is("setWindowSize"),
        lua: Is("set_window_size"),
        doc: "Asks the driver to resize a window.",
    },
    Door {
        rust: "Ui::focus_window",
        c: Is("kui_focus_window"),
        odin: Is("focus_window"),
        node: Is("focusWindow"),
        lua: Is("focus_window"),
        doc: "Asks the driver to bring a window to the front.",
    },
    Door {
        rust: "Ui::window_title",
        c: Is("kui_window_title"),
        odin: Is("window_title"),
        node: As("the root's `title` prop"),
        lua: As("the root's `title` field"),
        doc: "Declares the window's title this frame.",
    },
    Door {
        rust: "Ui::display_names",
        c: No("the host enumerates its own displays"),
        odin: No("the host enumerates its own displays"),
        node: Is("displayNames"),
        lua: Is("display_names"),
        doc: "The driver's current display names, indexed from zero; empty headlessly. Display indices may change when displays are connected or removed.",
    },
    Door {
        rust: "Ui::set_window_fullscreen",
        c: Is("kui_set_window_fullscreen"),
        odin: Is("set_window_fullscreen"),
        node: Is("setWindowFullscreen"),
        lua: Is("set_window_fullscreen"),
        doc: "Requests borderless fullscreen on the current or chosen display. A driver may decline; read window.fullscreen for the result.",
    },
    Door {
        rust: "Ui::set_window_visible",
        c: Is("kui_set_window_visible"),
        odin: Is("set_window_visible"),
        node: Is("setWindowVisible"),
        lua: Is("set_window_visible"),
        doc: "Shows or hides a window without discarding its context or session state.",
    },
    Door {
        rust: "Ui::set_window_close_hides",
        c: Is("kui_set_window_close_hides"),
        odin: Is("set_window_close_hides"),
        node: Is("setWindowCloseHides"),
        lua: Is("set_window_close_hides"),
        doc: "Opts into OS/chrome close hiding a window while another normal window remains visible. Closing the last visible window or explicitly quitting ends the session.",
    },
    Door {
        rust: "Ui::always_on_top",
        c: Is("kui_set_always_on_top"),
        odin: Is("set_always_on_top"),
        node: As("the root's `alwaysOnTop` prop"),
        lua: As("the root's `always_on_top` field"),
        doc: "Declares that the window sits above every other app's this frame (backlog C30).",
    },
    Door {
        rust: "Ui::secure_input",
        c: Is("kui_set_secure_input"),
        odin: Is("set_secure_input"),
        node: As("the root's `secureInput` prop"),
        lua: As("the root's `secure_input` field"),
        doc: "Declares that this frame wants secure keyboard entry while the window has the keyboard — a password prompt (backlog F85).",
    },
    Door {
        rust: "Ui::option_as_alt",
        c: Is("kui_set_option_as_alt"),
        odin: Is("set_option_as_alt"),
        node: As("the root's `optionAsAlt` prop"),
        lua: As("the root's `option_as_alt` field"),
        doc: "Declares which Option keys act as Alt in this window on macOS, so a dead key like ⌥u arrives as `<A-u>` (backlog F113).",
    },
    Door {
        rust: "Ui::ime_off",
        c: Is("kui_set_ime_off"),
        odin: Is("set_ime_off"),
        node: As("the root's `imeOff` prop"),
        lua: As("the root's `ime_off` field"),
        doc: "Declares that this window takes the keyboard as keys, with the input method off — no composition, and on a Mac no dead keys and no press-and-hold, so a held letter repeats (backlog F125).",
    },
    Door {
        rust: "Ui::window_command",
        c: As(
            "the chrome roles (`KuiSpec.window_role`) are the door; the verb is what `widgets::window_buttons` lowers to",
        ),
        odin: As("`window` on a node (`Spec.window`, the chrome roles) is the door"),
        node: As(
            "`KuiWindow.close()` for the one command the runner takes from outside a frame; the rest are `windowRole`",
        ),
        lua: As("`window_role`"),
        doc: "Minimize, toggle-maximize, start-drag, close — what a chrome node asks for on a press.",
    },
    Door {
        rust: "Core::window_title",
        c: Is("kui_window_title_get"),
        odin: Is("window_title_get"),
        node: Is("Ctx.windowTitle"),
        lua: No(GUEST),
        doc: "What the frame declared, for a driver applying it; a `KuiWindow` applies its own.",
    },
    Door {
        rust: "Core::always_on_top",
        c: Is("kui_always_on_top_get"),
        odin: Is("always_on_top_get"),
        node: Is("Ctx.alwaysOnTop"),
        lua: As("`env.window.always_on_top`, a reading"),
        doc: "The same for the level.",
    },
    Door {
        rust: "Core::secure_input",
        c: Is("kui_secure_input_get"),
        odin: Is("secure_input_get"),
        node: Is("Ctx.secureInput"),
        lua: No(GUEST),
        doc: "The same for the secure-input ask: what a driver with its own loop reads to make the platform call; the runner makes it for a `KuiWindow` and `kui_run`.",
    },
    Door {
        rust: "Core::option_as_alt",
        c: Is("kui_option_as_alt_get"),
        odin: Is("option_as_alt_get"),
        node: Is("Ctx.optionAsAlt"),
        lua: No(GUEST),
        doc: "The same for the Option-as-Alt ask: what a driver with its own loop reads to apply it to its window; the runner applies it for a `KuiWindow` and `kui_run`.",
    },
    Door {
        rust: "Core::ime_off",
        c: Is("kui_ime_off_get"),
        odin: Is("ime_off_get"),
        node: Is("Ctx.imeOff"),
        lua: No(GUEST),
        doc: "The same for the input-method ask: what a driver with its own loop reads to apply it to its window; the runner applies it for a `KuiWindow` and `kui_run`.",
    },
    Door {
        rust: "Core::take_window_commands",
        c: Is("kui_take_window_command"),
        odin: Is("take_window_command"),
        node: Is("Ctx.windowCommands"),
        lua: No(GUEST),
        doc: "Drains what the frame asked of the driver: open, close, resize, focus, redraw.",
    },
    Door {
        rust: "Core::window_closed",
        c: Is("kui_window_closed"),
        odin: Is("window_closed"),
        node: Is("Ctx.windowClosed"),
        lua: No(GUEST),
        doc: "The driver reports a window gone.",
    },
    Door {
        rust: "Core::dismiss_window",
        c: Is("kui_window_dismissed"),
        odin: Is("window_dismissed"),
        node: Is("Ctx.windowDismissed"),
        lua: No(GUEST),
        doc: "The driver reports a popup dismissed, with why (ADR 0003 step 4).",
    },
    // -- Theme, metrics, tokens --------------------------------------------
    Door {
        rust: "Core::set_theme",
        c: Is("kui_theme_set"),
        odin: Is("theme_set"),
        node: Is("setTheme"),
        lua: No("read-only: the palette is the host's (ADR 0019)"),
        doc: "Pins a whole palette.",
    },
    Door {
        rust: "Core::set_theme_pair",
        c: Is("kui_theme_set_pair"),
        odin: Is("theme_set_pair"),
        node: As("`setTheme({ light, dark })`: an override object for each half"),
        lua: No("as `set_theme`"),
        doc: "One palette for each appearance, picked from `system` every frame (ADR 0061).",
    },
    Door {
        rust: "Theme::derive",
        c: Is("kui_theme_derive"),
        odin: Is("theme_derive"),
        node: As("each half of `setTheme({ light, dark })` starts from it"),
        lua: No("as `set_theme`"),
        doc: "The stock palette for an appearance and an accent, with no context.",
    },
    Door {
        rust: "Core::set_accent",
        c: Is("kui_theme_set_accent"),
        odin: Is("theme_set_accent"),
        node: Is("setAccent"),
        lua: No("as `set_theme`"),
        doc: "Pins an accent and keeps the OS's base.",
    },
    Door {
        rust: "Ui::theme",
        c: Is("kui_theme"),
        odin: Is("theme"),
        node: Is("theme"),
        lua: As("`env.theme`, a reading"),
        doc: "The palette in effect (`THEME_ROLES`).",
    },
    Door {
        rust: "Core::set_metrics",
        c: Is("kui_metrics_set"),
        odin: Is("metrics_set"),
        node: Is("setMetrics"),
        lua: No("as `set_theme` (backlog T2)"),
        doc: "Pins the built-in controls' sizes.",
    },
    Door {
        rust: "Ui::metrics",
        c: Is("kui_metrics"),
        odin: Is("metrics"),
        node: Is("metrics"),
        lua: As("`env.metrics`, a reading"),
        doc: "The sizes in effect (`METRIC_ROLES`).",
    },
    Door {
        rust: "Ui::set_tokens",
        c: Is("kui_tokens_set"),
        odin: Is("tokens_set"),
        node: Is("setTokens"),
        lua: Is("set_tokens"),
        doc: "Declares the origin's colour and length tokens (ADR 0027).",
    },
    Door {
        rust: "Tokens::family",
        c: Is("kui_tokens_families"),
        odin: Is("tokens_families"),
        node: As("`families` in `setTokens`"),
        lua: As("`families` in `set_tokens`"),
        doc: "Adds font family tokens, each picked from a fallback list (ADR 0049).",
    },
    Door {
        rust: "Core::add_dtcg",
        c: Is("kui_tokens_load_dtcg"),
        odin: Is("tokens_load_dtcg"),
        node: Is("kui.loadTokens"),
        lua: Is("load_tokens"),
        doc: "Loads a DTCG token file or resolver (ADR 0062): colours with two halves, lengths, families; Node and Lua answer the table, C adds it.",
    },
    Door {
        rust: "Tokens::derive",
        c: Is("kui_tokens_derive"),
        odin: Is("tokens_derive"),
        node: As("a colour with `from` in `setTokens`"),
        lua: As("a colour with `from` in `set_tokens`"),
        doc: "Adds derived colours to the declared ones (ADR 0028).",
    },
    Door {
        rust: "Ui::tokens",
        c: As("`kui_token_color` / `kui_token_length` / `kui_token_family`, one name at a time"),
        odin: As("`token_color` / `token_length` / `token_family`, one name at a time"),
        node: Is("tokens"),
        lua: As("`env.tokens`, a reading"),
        doc: "The tokens in effect, resolved for the appearance.",
    },
    Door {
        rust: "Core::tokens_declared",
        c: No(
            "a plugin declares in every `kui_ext_view` and pays the parse; a reader that lets it skip the second is one line, once a plugin asks for it",
        ),
        odin: No(ODIN_IS_C),
        node: No("an app declares once, before its loop"),
        lua: No("the `tokens` global is declared once, at load"),
        doc: "Whether an origin declared tokens.",
    },
    // -- Diagnostics and devtools ------------------------------------------
    Door {
        rust: "Core::set_diagnostics",
        c: Is("kui_set_diagnostics"),
        odin: Is("set_diagnostics"),
        node: Is("setDiagnostics"),
        lua: No(GUEST),
        doc: "Turns the per-frame checks on.",
    },
    // -- Input feel ---------------------------------------------------------
    Door {
        rust: "Core::set_smooth_wheel",
        c: Is("kui_set_smooth_wheel"),
        odin: Is("set_smooth_wheel"),
        node: Is("setSmoothWheel"),
        lua: No(GUEST),
        doc: "Whether a wheel's notch glides on a scroll container (ADR 0050): on by default; off, a notch jumps on the next frame. The system's reduced motion jumps either way.",
    },
    Door {
        rust: "Core::smooth_wheel",
        c: Is("kui_smooth_wheel"),
        odin: Is("smooth_wheel"),
        node: Is("smoothWheel"),
        lua: No(GUEST),
        doc: "That switch, read back.",
    },
    Door {
        rust: "Core::set_wheel_acceleration",
        c: Is("kui_set_wheel_acceleration"),
        odin: Is("set_wheel_acceleration"),
        node: Is("setWheelAcceleration"),
        lua: No(GUEST),
        doc: "Whether rapid wheel notches travel farther on scroll containers. Off by default. Pixel scrolling and scroll handlers are unaffected.",
    },
    Door {
        rust: "Core::wheel_acceleration",
        c: Is("kui_wheel_acceleration"),
        odin: Is("wheel_acceleration"),
        node: Is("wheelAcceleration"),
        lua: No(GUEST),
        doc: "That switch, read back.",
    },
    Door {
        rust: "Core::set_max_wheel_acceleration",
        c: Is("kui_set_max_wheel_acceleration"),
        odin: Is("set_max_wheel_acceleration"),
        node: Is("setMaxWheelAcceleration"),
        lua: No(GUEST),
        doc: "Maximum travel multiplier for rapid wheel notches. Defaults to 2.",
    },
    Door {
        rust: "Core::max_wheel_acceleration",
        c: Is("kui_max_wheel_acceleration"),
        odin: Is("max_wheel_acceleration"),
        node: Is("maxWheelAcceleration"),
        lua: No(GUEST),
        doc: "The maximum wheel travel multiplier.",
    },
    Door {
        rust: "Core::set_wheel_feel",
        c: Is("kui_set_wheel_feel"),
        odin: Is("set_wheel_feel"),
        node: Is("setWheelFeel"),
        lua: No(GUEST),
        doc: "How a wheel's notch scrolls (`WheelFeel`): the base travel per line (48 px by default), the glide's response (0.27 s) and its kick (0.6).",
    },
    Door {
        rust: "WheelFeel::preset",
        c: As("`kui_set_wheel_preset`, which sets it"),
        odin: As("`set_wheel_preset`, which sets it"),
        node: As("a name to `setWheelFeel`"),
        lua: No(GUEST),
        doc: "A feel by name, slow to fast: `gentle`, `relaxed`, `standard` (the default), `swift`; `brisk` aliases `standard`.",
    },
    Door {
        rust: "Core::wheel_feel",
        c: Is("kui_wheel_feel"),
        odin: Is("wheel_feel"),
        node: Is("wheelFeel"),
        lua: No(GUEST),
        doc: "That feel, read back as clamped.",
    },
    Door {
        rust: "Core::set_edge_scroll_feel",
        c: Is("kui_set_edge_scroll_feel"),
        odin: Is("set_edge_scroll_feel"),
        node: Is("setEdgeScrollFeel"),
        lua: No(GUEST),
        doc: "How a held drag scrolls a container at its edge (`EdgeScrollFeel`): the zone's depth (60 px by default), the speed at its edge (500 px/s) along a curve (2, quadratic), a ramp while held (6 times over 1.5 s), a cap (3000 px/s) and the pull-back that restarts the ramp (8 px).",
    },
    Door {
        rust: "EdgeScrollFeel::preset",
        c: As("`kui_set_edge_scroll_preset`, which sets it"),
        odin: As("`set_edge_scroll_preset`, which sets it"),
        node: As("a name to `setEdgeScrollFeel`"),
        lua: No(GUEST),
        doc: "A feel by name, slow to fast: `gentle`, `standard` (the default), `brisk`.",
    },
    Door {
        rust: "Core::edge_scroll_feel",
        c: Is("kui_edge_scroll_feel"),
        odin: Is("edge_scroll_feel"),
        node: Is("edgeScrollFeel"),
        lua: No(GUEST),
        doc: "That feel, read back as clamped.",
    },
    Door {
        rust: "Core::take_warnings",
        c: Is("kui_take_warnings"),
        odin: Is("take_warnings"),
        node: Is("warnings"),
        lua: No("the host drains and the Lua runner prints"),
        doc: "Drains the warnings raised since the last call.",
    },
    Door {
        rust: "Core::warnings_raised",
        c: No(
            "the C smoke round drains `kui_take_warnings` after each frame; a non-draining reader waits for a C harness that needs one",
        ),
        odin: No(ODIN_IS_C),
        node: Is("warningsRaised"),
        lua: No(GUEST),
        doc: "The warnings raised so far, undrained, which is what an example's self-check reads (ADR 0021).",
    },
    Door {
        rust: "Core::set_devtools",
        c: Is("kui_set_devtools"),
        odin: Is("set_devtools"),
        node: Is("setDevtools"),
        lua: No(GUEST),
        doc: "Turns the devtools panel on.",
    },
    Door {
        rust: "Core::devtools",
        c: Is("kui_devtools"),
        odin: Is("devtools"),
        node: Is("devtools"),
        lua: No(GUEST),
        doc: "Whether it is on.",
    },
    Door {
        rust: "Core::set_devtools_dock",
        c: Is("kui_set_devtools_dock"),
        odin: Is("set_devtools_dock"),
        node: Is("setDevtoolsDock"),
        lua: No(GUEST),
        doc: "Where it sits.",
    },
    Door {
        rust: "Core::devtools_dock",
        c: Is("kui_devtools_dock"),
        odin: Is("devtools_dock"),
        node: Is("devtoolsDock"),
        lua: No(GUEST),
        doc: "Where it sits, read back.",
    },
    Door {
        rust: "Core::host_rect",
        c: Is("kui_host_rect"),
        odin: Is("host_rect"),
        node: Is("hostArea"),
        lua: No(GUEST),
        doc: "Where the frame laid the host out in the window, logical px: the viewport with its origin, which is what tells the app's quads from the dock's (backlog F92).",
    },
    Door {
        rust: "Core::set_devtools_theme",
        c: Is("kui_set_devtools_theme"),
        odin: Is("set_devtools_theme"),
        node: Is("setDevtoolsTheme"),
        lua: No(GUEST),
        doc: "Seeds the panel's theme override.",
    },
    Door {
        rust: "Core::set_devtools_key",
        c: Is("kui_set_devtools_key"),
        odin: Is("set_devtools_key"),
        node: Is("setDevtoolsKey"),
        lua: No(GUEST),
        doc: "Respells the chord that moves the keyboard into the panel (`Ctrl+Shift+I` by default).",
    },
    Door {
        rust: "Core::devtools_key",
        c: Is("kui_devtools_key"),
        odin: Is("devtools_key"),
        node: Is("devtoolsKey"),
        lua: No(GUEST),
        doc: "That chord, read back in its portable spelling.",
    },
    Door {
        rust: "Ui::devtools_tab",
        c: Is("kui_devtools_tab"),
        odin: Is("devtools_tab"),
        node: As("`<devtoolsTab name label component props/>`"),
        lua: As("`devtools_tab { name=, label=, component=, props= }`"),
        doc: "Declares a devtools tab whose body places the component named, with the host's props and the panel's facts, while it is on show (ADR 0032, ADR 0067).",
    },
    Door {
        rust: "Ui::devtools_tab_with",
        c: Is("kui_devtools_tab_open"),
        odin: Is("devtools_tab_open"),
        node: As(
            "`<devtoolsTab name label>{() => …}</devtoolsTab>`, the function child called only while the tab is on show",
        ),
        lua: As(
            "`devtools_tab { name=, label=, view = function(env) … end }`, called only while the tab is on show",
        ),
        doc: "Declares a devtools tab the host draws itself, and draws it only while it is on show.",
    },
    Door {
        rust: "Core::devtools_shown_tab",
        c: No(
            "a C host's open answers whether the tab is on show (`kui_devtools_tab_open`); nothing encodes ahead of the core there",
        ),
        odin: No(ODIN_IS_C),
        node: Is("devtoolsShownTab"),
        lua: No("the runner's converter reads it for the script (ADR 0032, decision 3)"),
        doc: "The declared devtools tab on show, which a data binding reads once a frame to call the tab's function.",
    },
    Door {
        rust: "Core::devtools_selected",
        c: Is("kui_devtools_selected"),
        odin: Is("devtools_selected"),
        node: Is("devtoolsSelected"),
        lua: No(GUEST),
        doc: "The node the panel's tree tab has selected (ADR 0032, decision 4).",
    },
    Door {
        rust: "Core::devtools_hovered",
        c: Is("kui_devtools_hovered"),
        odin: Is("devtools_hovered"),
        node: Is("devtoolsHovered"),
        lua: No(GUEST),
        doc: "The tree row under the pointer.",
    },
    Door {
        rust: "Core::devtools_picked",
        c: Is("kui_devtools_picked"),
        odin: Is("devtools_picked"),
        node: Is("devtoolsPicked"),
        lua: No(GUEST),
        doc: "The node the picker is over.",
    },
    Door {
        rust: "Core::set_devtools_pick",
        c: Is("kui_set_devtools_pick"),
        odin: Is("set_devtools_pick"),
        node: Is("setDevtoolsPick"),
        lua: No(GUEST),
        doc: "Raises the panel's picker from outside it, or puts it away; raised from a declared tab, the pick lands in `devtools_selected` and the tab stays up.",
    },
    Door {
        rust: "Core::devtools_picking",
        c: Is("kui_devtools_picking"),
        odin: Is("devtools_picking"),
        node: Is("devtoolsPicking"),
        lua: No(GUEST),
        doc: "Whether the picker is up.",
    },
    Door {
        rust: "Core::set_devtools_selected",
        c: Is("kui_set_devtools_selected"),
        odin: Is("set_devtools_selected"),
        node: Is("setDevtoolsSelected"),
        lua: No(GUEST),
        doc: "Selects and reveals a node in the tree tab from outside the panel.",
    },
    Door {
        rust: "Core::set_devtools_tab",
        c: Is("kui_set_devtools_tab"),
        odin: Is("set_devtools_tab"),
        node: Is("setDevtoolsTab"),
        lua: No(GUEST),
        doc: "Shows the panel's tab named — one of its own, in any case, or a declared one, as declared — from outside the panel, as the strip's click does; a hidden panel comes back docked.",
    },
    Door {
        rust: "Core::devtools_current_tab",
        c: Is("kui_devtools_current_tab"),
        odin: Is("devtools_current_tab"),
        node: Is("devtoolsCurrentTab"),
        lua: No(GUEST),
        doc: "The tab the panel is on, by name.",
    },
    Door {
        rust: "Core::set_devtools_legend",
        c: Is("kui_set_devtools_legend"),
        odin: Is("set_devtools_legend"),
        node: Is("setDevtoolsLegend"),
        lua: No(GUEST),
        doc: "The key legend the panel's facts tab shows.",
    },
    Door {
        rust: "Core::set_inspect",
        c: Is("kui_set_inspect"),
        odin: Is("set_inspect"),
        node: Is("setInspect"),
        lua: No(GUEST),
        doc: "Turns the per-frame node snapshot behind `nodes` on.",
    },
    Door {
        rust: "Core::nodes",
        c: Is("kui_nodes"),
        odin: Is("nodes"),
        node: Is("nodes"),
        lua: No(GUEST),
        doc: "The last frame's nodes with what layout and the declarations made of them — a tree view's and an inspector's data.",
    },
    // -- The recording (docs/adr/0058-a-recording-is-a-timeline.md) -------
    // Off, every door here is a no-op on a flag; `perf_measuring` says so.
    Door {
        rust: "Ui::span",
        c: No(
            "no closure crosses kui.h: `kui_span_begin` before the work and `kui_span_end` after it",
        ),
        odin: No(ODIN_IS_C),
        node: Is("span"),
        lua: Is("span"),
        doc: "Runs a function inside a span of that name, on the timeline the Perf tab and a trace file show, and returns what it returned.",
    },
    Door {
        rust: "Core::span_begin",
        c: Is("kui_span_begin"),
        odin: Is("span_begin"),
        node: Is("spanBegin"),
        lua: As("`env.span(name, fn)`, the closure form"),
        doc: "Begins a span inside the one open now, recording the node the builder has open; its id, 0 while nothing is recorded. A span left open when its frame ends is closed there and marked cut.",
    },
    Door {
        rust: "Core::span_end",
        c: Is("kui_span_end"),
        odin: Is("span_end"),
        node: Is("spanEnd"),
        lua: As("`env.span(name, fn)` ends it as `fn` returns or throws"),
        doc: "Ends the span an id names, and any opened inside it and left open; 0, or an id with no begin, is nothing.",
    },
    Door {
        rust: "Core::perf_measure",
        c: Is("kui_perf_measure"),
        odin: Is("perf_measure"),
        node: Is("perfMeasure"),
        lua: Is("perf_measure"),
        doc: "A span timed elsewhere — a parse on another thread, a job — of so many ms, ending now, on the track named for it.",
    },
    Door {
        rust: "Core::perf_count",
        c: Is("kui_perf_count"),
        odin: Is("perf_count"),
        node: Is("perfCount"),
        lua: Is("perf_count"),
        doc: "Adds to this frame's counter of that name.",
    },
    Door {
        rust: "Core::perf_gauge",
        c: Is("kui_perf_gauge"),
        odin: Is("perf_gauge"),
        node: Is("perfGauge"),
        lua: Is("perf_gauge"),
        doc: "Sets a reading — a footprint, a buffer's bytes — held until set again.",
    },
    Door {
        rust: "Core::perf_mark",
        c: Is("kui_perf_mark"),
        odin: Is("perf_mark"),
        node: Is("perfMark"),
        lua: Is("perf_mark"),
        doc: "Puts an instant on the timeline: a file opened, a command run.",
    },
    Door {
        rust: "Core::perf_note",
        c: Is("kui_perf_note"),
        odin: Is("perf_note"),
        node: Is("perfNote"),
        lua: Is("perf_note"),
        doc: "Puts a line on the timeline — what the numbers beside it cannot say, \"editor moved, reads fs.stat\" — shown in its frame's detail; at most 64 a frame and its gap, of 512 bytes each.",
    },
    Door {
        rust: "perf::span_begin",
        c: Is("kui_thread_span_begin"),
        odin: Is("thread_span_begin"),
        node: Is("kui.threadSpanBegin"),
        lua: No(LUA_SPAN_HERE),
        doc: "Begins a span where no core is at hand — inside a script runtime, a library deep in a stack — on the recording of the core whose span is open on this thread, nested in the span open now, under its origin and node; 0 while none is.",
    },
    Door {
        rust: "perf::span_end",
        c: Is("kui_thread_span_end"),
        odin: Is("thread_span_end"),
        node: Is("kui.threadSpanEnd"),
        lua: No(LUA_SPAN_HERE),
        doc: "Ends the thread span an id names, and any opened inside it and left open; one still open when the core's last span closes is closed there and marked cut.",
    },
    Door {
        rust: "perf::span",
        c: No(
            "no guard crosses kui.h: `kui_thread_span_begin` before the work and `kui_thread_span_end` after it",
        ),
        odin: No(ODIN_IS_C),
        node: No(
            "a JS value has no drop to end it on: `threadSpanBegin` before the work and `threadSpanEnd` after it",
        ),
        lua: No(LUA_SPAN_HERE),
        doc: "A thread span that ends when the guard it returns drops.",
    },
    Door {
        rust: "Core::perf_measuring",
        c: Is("kui_perf_measuring"),
        odin: Is("perf_measuring"),
        node: Is("perfMeasuring"),
        lua: Is("perf_measuring"),
        doc: "Whether anything is recorded — the Perf tab recording or on show, `KUI_PERF_TRACE`, a `tracing` subscriber — so an app skips reading clocks of its own for the recording's doors.",
    },
    Door {
        rust: "Ui::request_frame_for",
        c: Is("kui_request_frame_for"),
        odin: Is("request_frame_for"),
        node: Is("requestFrameFor"),
        lua: Is("request_frame_for"),
        doc: "Asks for a frame and names why: `owed_by` lists it under the name, and a recording's causes read `request: why`.",
    },
    Door {
        rust: "Core::note_wake",
        c: Is("kui_note_wake"),
        odin: Is("note_wake"),
        node: Is("noteWake"),
        lua: No(GUEST),
        doc: "A wake by name reached the window: the next frame's causes read `wake: name`. For a host whose own thread or loop woke it.",
    },
    Door {
        rust: "Waker::named",
        c: As(
            "`kui_waker` hands out the runner's waker under `kui_run`, which `kui_waker_wake_named` wakes by name; `kui_waker_wake`, `kui_waker_wake_at`, `kui_waker_clone` and `kui_waker_free` beside it",
        ),
        odin: As(
            "`waker` and `waker_wake_named`, with `waker_wake`, `waker_wake_at`, `waker_clone` and `waker_free`",
        ),
        node: No(
            "libuv is the addon's timer (D4): a completion runs on the loop between pumps, and `noteWake` names it there",
        ),
        lua: No(GUEST),
        doc: "A waker whose wakes carry a name, read `wake: name` among the next frame's causes; any thread may hold one.",
    },
    Door {
        rust: "Core::set_perf_recording",
        c: Is("kui_set_perf_recording"),
        odin: Is("set_perf_recording"),
        node: Is("setPerfRecording"),
        lua: No(GUEST),
        doc: "Starts a recording, dropping what was kept, or stops one and keeps it — the Perf tab's record button.",
    },
    Door {
        rust: "Core::perf_recording",
        c: Is("kui_perf_recording"),
        odin: Is("perf_recording"),
        node: Is("perfRecording"),
        lua: No(GUEST),
        doc: "Whether a recording runs.",
    },
    Door {
        rust: "Core::perf_trace",
        c: Is("kui_perf_trace"),
        odin: Is("perf_trace"),
        node: Is("perfTrace"),
        lua: No(GUEST),
        doc: "What is kept — the last recording, or the frames the Perf tab shows — as `kui-trace` bytes, a `.kuitrace` file's.",
    },
    Door {
        rust: "Core::perf_flush",
        c: Is("kui_perf_flush"),
        odin: Is("perf_flush"),
        node: Is("perfFlush"),
        lua: No(GUEST),
        doc: "Writes out what the file `KUI_PERF_TRACE` names holds so far.",
    },
    // -- Extensions --------------------------------------------------------
    Door {
        rust: "Ui::add_extension",
        c: Is("kui_ctx_add_extension"),
        odin: Is("ctx_add_extension"),
        node: Is("Ctx.addExtension"),
        lua: Is("add_extension"),
        doc: "Loads a plugin under a namespace; a `KuiWindow` takes its list at construction (`extensions`).",
    },
    Door {
        rust: "Ui::share_extension",
        c: Is("kui_ctx_share_extension"),
        odin: Is("ctx_share_extension"),
        node: Is("shareExtension"),
        lua: Is("share_extension"),
        doc: "Register a second namespace over a loaded Lua interpreter, with its own components, contributions and event origin. The script runs once.",
    },
    Door {
        rust: "Ui::set_contributions",
        c: Is("kui_ctx_set_contributions"),
        odin: Is("ctx_set_contributions"),
        node: Is("setContributions"),
        lua: Is("set_contributions"),
        doc: "Replace one provider's contributions. An empty list removes them all. Invalid declarations leave the previous list intact.",
    },
    Door {
        rust: "Ui::slot_contributors",
        c: Is("kui_slot_contributors"),
        odin: Is("slot_contributors"),
        node: Is("slotContributors"),
        lua: Is("slot_contributors"),
        doc: "Count components contributed to a named slot before placing it. Omit an empty slot's wrapper to avoid an extra gap.",
    },
    Door {
        rust: "Ui::component",
        c: Is("kui_component"),
        odin: Is("component"),
        node: As("`<component name props groups fresh>children</component>`"),
        lua: As("`component(name, props, children)`"),
        doc: "Places a component an extension provides — `ns/root` is an extension's view — keyed by where it is or by `key` in its props (a string by name, an integer by data index as `open_indexed`, so a list's rows keep their instances as it shifts): its fill reads the props, its events arrive as the messages in its `on*` props, the host's children are built where it asks, and an unchanged instance is replayed without the extension (ADR 0060, ADR 0067).",
    },
    Door {
        rust: "Ui::memo",
        c: Is("kui_memo"),
        odin: Is("memo"),
        node: As(
            "`memo(key, deps, () => jsx)` in a view caches the JS result before encoding. List every captured value and surface reading in `deps` (compared with `Object.is`).",
        ),
        lua: As("`memo(key, deps, function() return … end)`"),
        doc: "A part of the view built once and pushed again while `deps` hold (backlog F285): the function runs on the first frame, and after it only when `deps` differ or a fact of the frame it read moved (a hover it asked about, a scroll, the theme); otherwise what it built is pushed again without calling it, on the journal a component instance replays by. Keyed by a label, or a data index (`memo_indexed`, `kui_memo_indexed`, an integer key in Lua); its nodes are the view's own, their events and labels too; a memo inside a memo is kept on its own. `try_memo` keeps nothing when the body fails.",
    },
    Door {
        rust: "Ui::lazy",
        c: Is("kui_lazy"),
        odin: Is("lazy"),
        node: As("`<Lazy needs={{ w, h }} render={() => …} fallback={() => …} />`"),
        lua: As(
            "a child table `{ needs = { w =, h = }, render = function() … end, fallback = … }`",
        ),
        doc: "A branch built only when its parent offers the room it needs, laid out at exactly that size, with a fallback otherwise (ADR 0069): decided from the last layout's room, the frame built once more when this one's says otherwise, replayed with the component instance it is in while its decision holds.",
    },
    Door {
        rust: "Ui::lazy_query",
        c: As("`kui_lazy` with a `query` map of conditions"),
        odin: As("`lazy` with a `query` map of conditions"),
        node: As("`<Lazy query={{ width: { below: 700 } }} render={…} fallback={…} />`"),
        lua: As("a child table `{ query = { width = { below = 700 } }, render =, fallback = }`"),
        doc: "A branch built while a query holds over its parent's size, the window's or the environment's (ADR 0069); a state condition in it is refused (`query-state`).",
    },
    Door {
        rust: "Core::rerun_owed",
        c: Is("kui_rerun_owed"),
        odin: Is("rerun_owed"),
        node: Is("rerunOwed"),
        lua: No(GUEST),
        doc: "Whether a lazy branch's decision disagreed with the frame just laid out (ADR 0069): a host driving its own loop builds the frame once more before drawing it. The runners do it themselves.",
    },
    Door {
        rust: "Core::hosted_lazy_choices",
        c: No("`kui_lazy` decides as it opens the branch, inside the build"),
        odin: No(ODIN_IS_C),
        node: Is("lazyChoices"),
        lua: No("a script's lazy table is decided as its view is lowered, inside the build"),
        doc: "What the last layout decided for each lazy branch a binding decided itself (`Core::lazy_open_as`), in build order: what a Node view, encoded before the frame can be asked, reads its next choices from (ADR 0069).",
    },
    Door {
        rust: "Ui::slot",
        c: Is("kui_slot"),
        odin: Is("slot"),
        node: As("`<slot name props/>`"),
        lua: As("`slot(name, props)`"),
        doc: "A contribution slot: places every component the loaded extensions contribute to `name` (`Extension::contributions`, Lua's `contributes`, C's `kui_ext_contributions`) as siblings here by ascending `order` (ties in load order), each with the slot's props and its events the host's messages with `from` naming the provider; answers how many where the binding can (ADR 0067).",
    },
    Door {
        rust: "Ui::children",
        c: Is("kui_children"),
        odin: Is("children"),
        node: No("a Node host places components; it fills none"),
        lua: As("`children(group)` in a component's function"),
        doc: "In a component's fill: builds the host's children of a group here, under the host's origin, keyed by the instance and the group, their events the host's (ADR 0060).",
    },
    Door {
        rust: "slot::emit",
        c: Is("kui_emit"),
        odin: Is("emit"),
        node: No("a Node host hears component events; it raises none"),
        lua: As("`emit(prop, fields)` returned from `on_event`"),
        doc: "An extension's answer to an event that raises one of its component's events: the host hears the message it passed for that prop, about the instance (ADR 0060).",
    },
    Door {
        rust: "FileService::submit",
        c: As(
            "`kui_files_new`, `kui_files_start`, `kui_files_poll`, `kui_files_progress`, `kui_files_cancel`, `kui_files_shutdown` and `kui_files_free`",
        ),
        odin: As(
            "`files_new`, `files_start`, `files_poll`, `files_progress`, `files_cancel`, `files_shutdown` and `files_free`",
        ),
        node: As("`new FileService().start(request)` returns a job with a result promise"),
        lua: As("`kui.fs.start` in the desktop runner"),
        doc: "Runs a file job off the frame thread. Each accepted request delivers one result to its live owner. Share one service per run.",
    },
    Door {
        rust: "Channel::bytes",
        c: As("`kui_channel_bytes` and `kui_channel_get_bytes`"),
        odin: As("`channel_bytes` and `channel_get_bytes`"),
        node: As("`channel.bytes()` copies the data from a read into a Buffer"),
        lua: As("a byte channel from a desktop file read"),
        doc: "A byte channel can be passed directly from a file read to a write.",
    },
    Door {
        rust: "Channel::table",
        c: As(
            "`kui_channel_new`, `kui_channel_add_f64` / `_i64` / `_str`, then `kui_channel_finish`",
        ),
        odin: As("`channel_new`, `channel_add_f64` / `_i64` / `_str`, then `channel_finish`"),
        node: As("`new Channel({ … })`"),
        lua: As("`channel { name = {…}, … }`"),
        doc: "Makes a channel (ADR 0065): named columns of one length the core owns, read by row and column wherever its handle goes — a component's props, a message, another thread.",
    },
    Door {
        rust: "Channel::reduce",
        c: Is("kui_channel_reduce"),
        odin: Is("channel_reduce"),
        node: As("`channel.reduce(col, from, to, buckets)`, a typed array per field"),
        lua: As("`ch:reduce(col, from, to, n)`, a list per field"),
        doc: "Buckets a number column's rows `from` up to `to` into at most `n`, each one's least, greatest, first and last value and their rows (backlog C95): a chart's pixel columns of a hundred thousand rows without the rows crossing into the binding.",
    },
    Door {
        rust: "Channel::append",
        c: Is("kui_channel_append"),
        odin: Is("channel_append"),
        node: As("`channel.append(columns, cap)`"),
        lua: As("`ch:append(columns, cap)`"),
        doc: "The next revision with more rows after this one's, the oldest past `cap` dropped (backlog C147): this revision's rows are shared with the next, so a growing log costs its new lines.",
    },
    Door {
        rust: "Channel::filter",
        c: As(
            "`kui_channel_filter_f64` (a range, `min == max` for one value) and `kui_channel_filter_str` (equal, contains, contains in any case)",
        ),
        odin: As("`channel_filter_f64` and `channel_filter_str`"),
        node: As(
            "`channel.filter(col, { eq | contains, caseSensitive | min, max }, rows)`, a `Uint32Array`",
        ),
        lua: As("`ch:filter(col, { eq | contains, case | min, max }, rows)`, a list"),
        doc: "The rows — all, or a given list's — whose cell in a column is a value, holds a string or lies in a range (backlog C148): a view built in Rust, not in the binding.",
    },
    Door {
        rust: "Channel::sort",
        c: Is("kui_channel_sort"),
        odin: Is("channel_sort"),
        node: As("`channel.sort(col, descending, rows)`, a `Uint32Array`"),
        lua: As("`ch:sort(col, descending, rows)`, a list"),
        doc: "The rows — all, or a given list's — ordered by a column, ties in order and NaN last (backlog C148).",
    },
    Door {
        rust: "Channel::take",
        c: Is("kui_channel_take"),
        odin: Is("channel_take"),
        node: As("`channel.take(rows)`"),
        lua: As("`ch:take(rows)`"),
        doc: "A new channel of the rows given, in that order (backlog C148): a filtered or sorted view to hand a component.",
    },
    Door {
        rust: "Channel::lanes",
        c: As("`kui_channel_lanes`, read with `kui_channel_lanes_window`, `_count` and `_extent`"),
        odin: As("`channel_lanes`, read with `channel_lanes_window`, `_count` and `_extent`"),
        node: As("`channel.lanes(start, len, lane)`, read with `lanes.window(lane, v0, v1, min)`"),
        lua: As("`ch:lanes(start, len, lane)`, read with `lanes:window(lane, v0, v1, min)`"),
        doc: "A channel's intervals on lanes, built once in Rust, read a window at a time at a level of detail — about a run a pixel, whatever the rows behind them (ADR 0075): what a waterfall draws a million spans as.",
    },
    Door {
        rust: "SeriesWindow::new",
        c: No("series projection is available in Rust and Lua"),
        odin: No(ODIN_IS_C),
        node: No("series projection is available in Rust and Lua"),
        lua: As("`series_window(ch, options)`, read with `window:runs(field)`"),
        doc: "Project a channel snapshot to continuous runs of chart points within a plot.",
    },
    Door {
        rust: "SeriesCache::update",
        c: No("series projection is available in Rust and Lua"),
        odin: No(ODIN_IS_C),
        node: No("series projection is available in Rust and Lua"),
        lua: As("`series_cache()`, then `cache:update(ch, options)` and `cache:runs(index, axes)`"),
        doc: "Prepare the visible y range and reuse aligned reduction buckets while the chart pans.",
    },
    Door {
        rust: "Launcher::audio_output",
        c: No("the C runner uses the system output for UI sounds"),
        odin: No(ODIN_IS_C),
        node: No("the Node runner uses the system output for UI sounds"),
        lua: As("`kui.audio.set_output(id)` in the windowed desktop runner"),
        doc: "Returns the route for UI sounds. `OutputRoute::set` selects a device when playback and fades have finished. Omit the device to restore the system output.",
    },
    Door {
        rust: "Launcher::extensions",
        c: As("`kui_ctx_extension_count` / `kui_ctx_extension_namespace`, one at a time"),
        odin: As("`ctx_extension_count` / `ctx_extension_namespace`, one at a time"),
        node: Is("Ctx.extensionNamespaces"),
        lua: Is("extension_namespaces"),
        doc: "The namespaces loaded.",
    },
    // -- The driver's half: what a host does to run a core ----------------
    // Lua has none of these, for the one reason `GUEST` states; Node's are
    // on `Ctx` alone because a `KuiWindow`'s driver is the runner.
    Door {
        rust: "Core::frame",
        c: As("`kui_frame_begin` … `kui_frame_finish`"),
        odin: As("`frame_begin` … `frame_finish`, or `kui.frame` around a view"),
        node: Is("Ctx.frame"),
        lua: No(GUEST),
        doc: "Runs one frame: the view, layout, the draw list; `KuiWindow.setView` is the windowed form, the runner calling it.",
    },
    Door {
        rust: "Core::output",
        c: Is("kui_draw_data"),
        odin: Is("draw_data"),
        node: Is("quads"),
        lua: No(GUEST),
        doc: "The draw list: quads, clips, fragment and texture draws (`clips`, `fragmentDraws`, `textureDraws` beside `quads` in Node) and the frame's stats.",
    },
    Door {
        rust: "Core::take_pending_events",
        c: Is("kui_poll_event"),
        odin: Is("poll_event"),
        node: Is("pollEvents"),
        lua: As("`on_event(ev)`, pushed after each frame"),
        doc: "What the frame and the input since produced, for `update`.",
    },
    Door {
        rust: "Core::set_time",
        c: Is("kui_set_time"),
        odin: Is("set_time"),
        node: Is("Ctx.setTime"),
        lua: No(GUEST),
        doc: "The clock the tweens read; a window's runner sets it from the display.",
    },
    Door {
        rust: "Ui::exit_with",
        c: Is("kui_exit_with"),
        odin: Is("exit_with"),
        node: Is("exitWith"),
        lua: Is("exit_with"),
        doc: "Names the exit a node leaves by if this frame stops declaring it, over the one it declared: a throw a button aims.",
    },
    Door {
        rust: "Ui::request_frame_at",
        c: Is("kui_request_frame_at"),
        odin: Is("request_frame_at"),
        node: Is("requestFrameAt"),
        lua: Is("request_frame_at"),
        doc: "Asks for a frame at a time on the frame clock — a toast's expiry, a sequence's beat — with nothing owed until then.",
    },
    Door {
        rust: "Ui::after",
        c: Is("kui_timer_after"),
        odin: Is("timer_after"),
        node: Is("after"),
        lua: Is("after"),
        doc: "Schedules a one-shot message after a delay in milliseconds. Its ID belongs to the current window and component instance. Scheduling that ID again replaces it.",
    },
    Door {
        rust: "Ui::at",
        c: Is("kui_timer_at"),
        odin: Is("timer_at"),
        node: Is("at"),
        lua: Is("at"),
        doc: "Schedules a message at an absolute time in seconds on the frame clock. Replay preserves the deadline and unmount cancels it.",
    },
    Door {
        rust: "Ui::next_frame",
        c: Is("kui_timer_next_frame"),
        odin: Is("timer_next_frame"),
        node: Is("nextFrame"),
        lua: Is("next_frame"),
        doc: "Requests the next frame and delivers the message once it finishes.",
    },
    Door {
        rust: "Ui::cancel_timer",
        c: Is("kui_timer_cancel"),
        odin: Is("timer_cancel"),
        node: Is("cancelTimer"),
        lua: Is("cancel_timer"),
        doc: "Cancels a pending message for this owner. Returns false if the ID was not scheduled.",
    },
    Door {
        rust: "Core::next_frame_at",
        c: Is("kui_next_frame_at"),
        odin: Is("next_frame_at"),
        node: Is("nextFrameAt"),
        lua: No(GUEST),
        doc: "The earliest requested frame or timer deadline in seconds. With no deadline, returns infinity in C and Odin and null in Node.",
    },
    Door {
        rust: "Ui::now",
        c: Is("kui_now"),
        odin: Is("now"),
        node: Is("now"),
        lua: As("`env.now`, a reading"),
        doc: "The frame clock in seconds, the one the tweens read: what a view times its own deadlines by.",
    },
    Door {
        rust: "Ui::scale",
        c: Is("kui_scale"),
        odin: Is("scale"),
        node: As("`env().viewport.scale`, a reading"),
        lua: As("`env.scale`, a reading"),
        doc: "The display scale factor of the window being built, device pixels per logical px (backlog C127): what a view lands an edge on a whole physical pixel by, a whole logical px being one at integer scales only.",
    },
    Door {
        rust: "Core::env",
        c: As("`kui_env_set` and its four siblings, `ENV_FIELDS`' C column"),
        odin: As("`env_set` and its four siblings"),
        node: Is("Ctx.setEnv"),
        lua: No(GUEST),
        doc: "The host facts written in (the `env` field); a `KuiWindow`'s runner writes its own.",
    },
    Door {
        rust: "Ui::env",
        c: No("C is the host, so it writes the facts and has no reading (`ENV_FIELDS`)"),
        odin: No(ODIN_IS_C),
        node: Is("env"),
        lua: As("`env`, the view's argument"),
        doc: "The facts read back, `ENV_FIELDS` row for row.",
    },
    Door {
        rust: "Core::handle_input",
        c: As("`kui_input_cursor` … `kui_input_access`, one per `InputEvent`"),
        odin: As(
            "`input_cursor` … `input_access`, one per input event; `click` and `press` for a drive",
        ),
        node: As(
            "`Ctx.cursor` … `Ctx.access`, one per `InputEvent`; a `KuiWindow` refuses injection",
        ),
        lua: No(GUEST),
        doc: "Pointer, wheel, key, text, IME, assistive and OS file-drag input; a wheel gesture's latching is `scroll_gesture` (`kui_input_scroll_gesture`, `Ctx.scrollGesture`, backlog F107), and a wheel's notches, which glide, are `InputEvent::Wheel` in lines (`kui_input_wheel`, `Ctx.wheel`, ADR 0050); a trackpad's pinch, heard by an `onScroll` node as `zoom`, is `InputEvent::Pinch` (`kui_input_pinch`, `Ctx.pinch`, backlog F256); `press` / `release` are a click by label (`kui_input_press`, `Ctx.press`); the file drag is `drag_files` / `drop_files` / `drag_cancel` (ADR 0031); a file dialog's answer is `answer_files` (`kui_input_files`, `Ctx.answerFiles`, backlog C51); the documents the OS asked the app to open are `InputEvent::Open` (`kui_input_open`, `Ctx.openDocuments`, backlog F124).",
    },
    Door {
        rust: "Core::modifiers",
        c: Is("kui_input_modifiers"),
        odin: Is("input_modifiers"),
        node: Is("Ctx.modifiers"),
        lua: No(GUEST),
        doc: "The modifier state, reported on its own when the OS does (backlog AR22).",
    },
    Door {
        rust: "Core::release_held_keys",
        c: Is("kui_release_held_keys"),
        odin: Is("release_held_keys"),
        node: As(
            "`Ctx.setEnv({focused: false})` releases, as losing the keyboard does for every driver (ADR 0020)",
        ),
        lua: No(GUEST),
        doc: "Lets go of every key the focused sink holds.",
    },
    Door {
        rust: "Core::set_subpixel_text",
        c: Is("kui_set_subpixel_text"),
        odin: Is("set_subpixel_text"),
        node: No(NEVER_PAINTS),
        lua: No(GUEST),
        doc: "LCD subpixel coverage for outline glyphs, for a renderer that blends per channel.",
    },
    Door {
        rust: "Core::set_compact_sprites",
        c: No("raw C quad lists do not expose the sprite side table"),
        odin: No(ODIN_IS_C),
        node: No("the native window selects compact sprites for its renderer"),
        lua: No(GUEST),
        doc: "Allow a renderer with sprite support to consume large streamed batches as compact draws. Native windows enable this automatically. A host drawing ordinary image quads leaves it off.",
    },
    Door {
        rust: "Core::set_opacity_groups",
        c: Is("kui_set_opacity_groups"),
        odin: Is("set_opacity_groups"),
        node: Is("setOpacityGroups"),
        lua: No(GUEST),
        doc: "A faded subtree drawn as one picture, faded once (ADR 0056): its quads between group markers, unfaded by it. The runner turns it on for its windows; a headless driver turns it on to capture what a window shows, and a host drawing the quads itself once it draws groups.",
    },
    Door {
        rust: "Core::set_paint_audit",
        c: No(
            "a test aid with no door of its own: `KUI_PAINT_AUDIT=1` turns it on under kui-native's driver, and what it finds arrives as `paint-escape` warnings, which a C host already reads",
        ),
        odin: No(ODIN_IS_C),
        node: As(
            "`KUI_PAINT_AUDIT=1` in the environment: a window is kui-native's driver, and what the audit finds arrives as `paint-escape` warnings",
        ),
        lua: As(
            "`KUI_PAINT_AUDIT=1` in the environment of `kui run` (any kui-native driver): `paint-escape` warnings, and a headless run prints the counts at its end",
        ),
        doc: "The paint audit (ADR 0074): every frame's quads, glyphs and masks checked against the clip of the nearest box above their node that clips or scrolls, by what the node declares; one drawn outside raises `paint-escape`. `Core::paint_audit` reads the counts. A test aid, off by default.",
    },
    Door {
        rust: "Core::take_audio_commands",
        c: Is("kui_take_audio_commands"),
        odin: Is("take_audio_commands"),
        node: Is("Ctx.audioCommands"),
        lua: No(GUEST),
        doc: "Drains what the frame asked of the audio device; a `KuiWindow`'s device is the runner's.",
    },
    Door {
        rust: "Core::audio_ended",
        c: Is("kui_audio_ended"),
        odin: Is("audio_ended"),
        node: Is("Ctx.audioEnded"),
        lua: No(GUEST),
        doc: "The device reports a playback over.",
    },
    Door {
        rust: "Core::audio_truncated",
        c: Is("kui_audio_truncated"),
        odin: Is("audio_truncated"),
        node: Is("Ctx.audioTruncated"),
        lua: No(GUEST),
        doc: "The device reports a stop that cut a playback short — a one-shot node's removal becomes `truncated-playback`.",
    },
    Door {
        rust: "Core::audio_refused",
        c: Is("kui_audio_refused"),
        odin: Is("audio_refused"),
        node: Is("Ctx.audioRefused"),
        lua: No(GUEST),
        doc: "The device reports a play it would not take — a `refused` sound event and `playback-refused`.",
    },
    // -- The runner's options (`Launcher` in Rust, `WindowOptions` in Node,
    // `kui_run_with` in C). One row for the set, since they are one
    // decision: what a window opens as.
    Door {
        rust: "Launcher::size",
        c: As("`width` / `height` in the `KuiRunConfig` `kui_run_with` takes"),
        odin: As("`width` / `height` in the `Run_Config` `kui.run` takes"),
        node: As("`width` / `height` in `WindowOptions`"),
        lua: No(GUEST),
        doc: "The window's opening size; `min_size` / `max_size` / `chrome` / `text_aa` / `diagnostics` / `frame_latency` / `backdrop` are the rest of the set, and each binding's form carries them all (`min_w`, `chrome`, `text_aa`, `diagnostics`, `frame_latency`, `backdrop` in C and Odin; `minWidth`, `chrome`, `textAa`, `diagnostics`, `frameLatency`, `backdrop` in Node). `Launcher::devtools` and `Launcher::core` are the two the others reach another way: `kui_set_devtools` / `setDevtools` on the context, and the context handed to `kui_run_with` *is* the core.",
    },
    Door {
        rust: "Launcher::icon",
        c: Is("kui_set_icon"),
        odin: Is("set_icon"),
        node: As("`icon` in `WindowOptions`"),
        lua: No(GUEST),
        doc: "The icon every window of the app is created with — RGBA pixels and their size — shown by Windows in the title bar, Alt-Tab and the taskbar and by X11's window manager (backlog F86), and on macOS, where a window has none, as the app's in the Dock and ⌘Tab while it runs, unless the app is a bundle whose `Info.plist` names an icon (backlog F181); Wayland's is the `.desktop` file's. `Launcher::icon_resource` is the Windows executable's own icon resource, which wins there — C's `resource` argument, Node's `icon.resource`. C's is a free function called before `kui_run`, for `kui_on_teardown`'s reason.",
    },
    Door {
        rust: "Launcher::app_id",
        c: Is("kui_set_app_id"),
        odin: Is("set_app_id"),
        node: As("`appId` in `WindowOptions`"),
        lua: No(GUEST),
        doc: "The name the Linux desktop knows every window of the app by — the Wayland `app_id` and both halves of the X11 `WM_CLASS` — matched to the app's `.desktop` file, whose `Icon=` is then the window's (backlog F172). Nothing on Windows or macOS. C's is a free function called before `kui_run`, as `kui_set_icon` is.",
    },
    Door {
        rust: "Launcher::icon_bytes",
        c: As("`kui_decode_image`, then `kui_set_icon`"),
        odin: As("`decode_image`, then `set_icon`"),
        node: As("`kui.decodeImage`, then `icon` in `WindowOptions`"),
        lua: No(GUEST),
        doc: "The icon from an image file's bytes, a PNG most often, through the runner's decoder.",
    },
    Door {
        rust: "kui_native::decode_image",
        c: Is("kui_decode_image"),
        odin: Is("decode_image"),
        node: Is("kui.decodeImage"),
        lua: As("`kui.images.decode(bytes)` in the runner"),
        doc: "PNG, JPEG, WebP or GIF bytes to straight RGBA with the runner's decoder, the shape `add_image` takes; C's frees with `kui_pixels_free`.",
    },
    Door {
        rust: "kui_native::decode_animation",
        c: Is("kui_decode_animation"),
        odin: Is("decode_animation"),
        node: Is("kui.decodeAnimation"),
        lua: No(GUEST),
        doc: "Every frame of an animated GIF, APNG or WebP, each the whole canvas, with the seconds each shows and the loop count.",
    },
    Door {
        rust: "Animation::at",
        c: Is("kui_animation_at"),
        odin: Is("animation_at"),
        node: Is("kui.animationAt"),
        lua: No(GUEST),
        doc: "Which frame of an animation a moment shows and when the next is due: what `update_image` and `request_frame_at` take to play a GIF on the frame clock.",
    },
    Door {
        rust: "kui_native::capture",
        c: Is("kui_capture"),
        odin: Is("capture"),
        node: Is("capture"),
        lua: No(GUEST),
        doc: "The last finished frame as pixels (backlog C55): drawn again from the core's draw list on a GPU device of the process's own, with no window, and read back as straight RGBA in physical px over the theme's `bg` — a window's core or a headless one alike, between frames. What a window shows, less what the OS draws behind a translucent one. C's frees with `kui_pixels_free`.",
    },
    Door {
        rust: "kui_native::encode_image",
        c: Is("kui_encode_image"),
        odin: Is("encode_image"),
        node: Is("kui.encodeImage"),
        lua: No(GUEST),
        doc: "Straight RGBA as a file's bytes with the runner's encoders: PNG (lossless, fast), JPEG (a quality; alpha dropped), WebP (lossless) or GIF (256 colours) — a capture or a decoded image kept as a file by a test or a probe with no encoder of its own (ADR 0054). C's frees with `kui_pixels_free`.",
    },
    Door {
        rust: "kui_native::open_recording",
        c: Is("kui_open_recording"),
        odin: Is("open_recording"),
        node: Is("kui.openRecording"),
        lua: No(GUEST),
        doc: "Opens a recording in kui-perf, the trace inspector — `kui perf <path>` with the runner's kui, else the one on `PATH` — and returns once it has started (backlog F253): what a host applies the devtools' `OpenRecording` menu action with, showing the file in its folder should it fail.",
    },
    Door {
        rust: "kui_native::show_in_folder",
        c: Is("kui_show_in_folder"),
        odin: Is("show_in_folder"),
        node: Is("kui.showInFolder"),
        lua: No(GUEST),
        doc: "Shows a file or folder in the system's file manager — selected in Finder or Explorer, its folder opened elsewhere — and returns once it has started (backlog F203): \"Show in folder\" beside a file the app saved, and what a host applies the devtools' `ShowInFolder` menu action with. Fails, naming why, for a path that does not exist.",
    },
    Door {
        rust: "kui_native::open_external",
        c: Is("kui_open_external"),
        odin: Is("open_external"),
        node: Is("kui.openExternal"),
        lua: No(GUEST),
        doc: "Opens a file, a folder or a URL (`https:`, `mailto:`, …) with what the system opens it with, and returns once that has started (backlog F203): a saved report in its app, a link in the browser. Fails, naming why, for a path that does not exist.",
    },
    Door {
        rust: "AnimationEncoder::new",
        c: Is("kui_animation_encoder_new"),
        odin: Is("animation_encoder_new"),
        node: Is("kui.AnimationEncoder"),
        lua: No(GUEST),
        doc: "An animated PNG or GIF written a frame at a time, played a number of times or for ever: a recording of captures. It keeps the rectangle each frame changed, folds a frame that changed nothing into the time of the one before, and gives a frame too short for the format (1 ms for PNG, 20 ms for GIF) to the next. C's `kui_animation_encoder_free` drops one unwritten.",
    },
    Door {
        rust: "AnimationEncoder::add",
        c: Is("kui_animation_encoder_add"),
        odin: Is("animation_encoder_add"),
        node: As("`add` on a `kui.AnimationEncoder`"),
        lua: No(GUEST),
        doc: "A frame — the whole canvas, straight RGBA — and the seconds it shows.",
    },
    Door {
        rust: "AnimationEncoder::finish",
        c: Is("kui_animation_encoder_finish"),
        odin: Is("animation_encoder_finish"),
        node: As("`finish` on a `kui.AnimationEncoder`"),
        lua: No(GUEST),
        doc: "The file's bytes; the encoder is spent. C's frees with `kui_pixels_free`.",
    },
    Door {
        rust: "Core::capture_to",
        c: Is("kui_capture_to"),
        odin: Is("capture_to"),
        node: Is("captureTo"),
        lua: No(GUEST),
        doc: "Asks for the next frame the window draws, written to a path as a picture — `.png`, `.jpg`, `.webp` or `.gif` by the extension — and answered with a `capture` event in the message it names, the path in it and not the pixels (ADR 0055): a screenshot row or a bug report's attachment. The runner serves it after the frame is drawn, in every binding; a headless driver with `Captures::serve`. From a view, the frame that view builds.",
    },
    Door {
        rust: "Core::capture_to_clipboard",
        c: Is("kui_capture_to_clipboard"),
        odin: Is("capture_to_clipboard"),
        node: Is("captureToClipboard"),
        lua: No(GUEST),
        doc: "Asks for the next frame the window draws, put on the clipboard as a picture — \"Copy screenshot\" — and answered as `capture_to` is, with an empty path (ADR 0055).",
    },
    Door {
        rust: "Core::record_to",
        c: Is("kui_record_to"),
        odin: Is("record_to"),
        node: Is("recordTo"),
        lua: No(GUEST),
        doc: "Asks for every frame the window draws from the next one on, written to a path as an animated PNG (`.png` / `.apng`) or GIF when the recording stops, each frame shown until the next on the frame clock; answered as `capture_to` is, with the frames and seconds (ADR 0055). One at a time per window.",
    },
    Door {
        rust: "Core::stop_recording",
        c: Is("kui_stop_recording"),
        odin: Is("stop_recording"),
        node: Is("stopRecording"),
        lua: No(GUEST),
        doc: "Ends the window's recording with the next frame drawn, which it leaves out, and has its file written (ADR 0055).",
    },
    Door {
        rust: "Core::take_capture_commands",
        c: As("`kui_serve_captures`, which drains the queue and serves it"),
        odin: As("`serve_captures`, which drains the queue and serves it"),
        node: As("`Ctx.serveCaptures()`, which drains the queue and serves it"),
        lua: No(GUEST),
        doc: "Drains the captures and recordings asked for since the last drain, as data (ADR 0013): what a headless Rust test asserts a button asked for, with no GPU and no file.",
    },
    Door {
        rust: "Captures::serve",
        c: Is("kui_serve_captures"),
        odin: Is("serve_captures"),
        node: Is("Ctx.serveCaptures"),
        lua: No(GUEST),
        doc: "A headless driver's turn after a frame (ADR 0055): the core's capture commands served against the frame it finished — stills written, the recording fed or finished — and a `capture` event pending for each that named a message. The runner keeps one per window and serves it after every frame drawn, so a window's app never calls it; C's does nothing for the context `kui_run`'s view is handed.",
    },
    Door {
        rust: "App::teardown",
        c: Is("kui_on_teardown"),
        odin: As("the `teardown` procedure `kui.run` takes"),
        node: Is("KuiWindow.onTeardown"),
        lua: No(GUEST),
        doc: "The window going for good — its close button, Quit from the menu or the dock, a close command on it, a pumped runner ended — heard once, before `run` returns or the process exits, with nothing drawing: the place to keep what the app would lose with the window (backlog F74, the other two hosts under RG1). On macOS a Quit ends the process from inside the loop, so this is the only thing an app runs on ⌘Q — nothing after `run`, `kui_run` or `await runWindowed(...)` does, not even `process.on('exit')`. C's is a free function called before `kui_run`, with the run's `user`, since `kui_run`'s app is three arguments and not a struct. Node's is the window's door, called from inside the pump that saw the window go; `runWindowed` registers its config's `teardown(model)` there, and `createApp`'s `app.teardown()` runs the same one for a headless drive.",
    },
];

#[cfg(test)]
#[allow(clippy::disallowed_methods)]
mod tests {
    use super::*;

    /// A row's Rust spelling is a `pub fn` in the file its prefix names —
    /// `Ui::` in `ui.rs` (or an `impl Ui` under `runtime/`), `Core::` under `runtime/`, `SharedResources::`
    /// in `session.rs`, `Tokens::` in `tokens.rs`, `Channel::` in the
    /// `kui-channel` crate, `WheelFeel::` in `scroll.rs`, `EdgeScrollFeel::` in `edge_scroll.rs`, `Launcher::` and
    /// `Waker::` in the
    /// `kui-native` crate, `perf::` (the recording's free functions) under
    /// `runtime/`, `kui_native::` and `Animation::` in its
    /// `decode.rs` (or `capture.rs`, `encode.rs`, `system.rs`), and `App::` a method of that crate's `App` trait (a
    /// trait's `fn` is public without the word) — so a renamed or
    /// removed verb is a red row and not a stale one, which is the pin
    /// Rust's column can have without reflection.
    #[test]
    fn every_rust_spelling_is_a_public_fn() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let read = |p: std::path::PathBuf| std::fs::read_to_string(&p).unwrap_or_default();
        let mut runtime = read(root.join("runtime.rs"));
        for dir in ["runtime", "runtime/devtools"] {
            for entry in std::fs::read_dir(root.join(dir)).unwrap() {
                let p = entry.unwrap().path();
                if p.extension().is_some_and(|e| e == "rs") {
                    runtime.push_str(&read(p));
                }
            }
        }
        // `Ui`'s methods live in `ui.rs` and beside the core state they
        // reach, in `impl Ui` blocks under `runtime/` (the recording's).
        let ui = read(root.join("ui.rs")) + &runtime;
        let canvas = read(root.join("canvas.rs"));
        let vertex = read(root.join("vertex.rs"));
        let series = read(root.join("channel/series.rs"));
        let session = read(root.join("session.rs"));
        let tokens = read(root.join("tokens.rs"));
        let theme = read(root.join("theme.rs"));
        let scroll = read(root.join("scroll.rs"));
        let edge = read(root.join("edge_scroll.rs"));
        let slot = read(root.join("slot.rs"));
        // The channel is a crate of its own (ADR 0075), re-exported.
        let channel = read(root.join("../../kui-channel/src/lib.rs"))
            + &read(root.join("../../kui-channel/src/lanes.rs"));
        let menu = read(root.join("menu.rs"));
        let gpu = read(root.join("gpu.rs"));
        let files = read(root.join("../../kui-native/src/system/io.rs"));
        let launcher = read(root.join("../../kui-native/src/gui.rs"));
        let decode = read(root.join("../../kui-native/src/decode.rs"))
            + &read(root.join("../../kui-native/src/capture.rs"))
            + &read(root.join("../../kui-native/src/encode.rs"))
            + &read(root.join("../../kui-native/src/system.rs"));
        // The `App` trait's body: a method of it is a callback the app
        // writes, spelled `fn name(` and public by being the trait's.
        let app_source = read(root.join("../../kui-native/src/app.rs"));
        let app_trait = app_source
            .split_once("pub trait App {")
            .map(|(_, rest)| rest.split_once("\n}\n").map_or(rest, |(body, _)| body))
            .unwrap_or_default();
        for d in DOORS {
            let (ty, name) = d.rust.split_once("::").expect(d.rust);
            let src = match ty {
                "Ui" => &ui,
                "Core" => &runtime,
                "SharedResources" => &session,
                "Tokens" => &tokens,
                "Theme" => &theme,
                "slot" => &slot,
                "Channel" => &channel,
                "FileService" => &files,
                "Drawing" | "Recorder" | "SpriteBuffer" => &canvas,
                "VertexShader" => &vertex,
                "SeriesWindow" | "SeriesCache" => &series,
                "Menu" => &menu,
                "gpu" => &gpu,
                "WheelFeel" => &scroll,
                "EdgeScrollFeel" => &edge,
                "Launcher" | "Waker" => &launcher,
                "kui_native" | "Animation" | "AnimationEncoder" | "Captures" => &decode,
                "perf" => &runtime,
                "App" => app_trait,
                other => panic!("{}: {other} is not a prefix the table knows", d.rust),
            };
            let (public, any) = (
                format!("{}fn {name}(", if ty == "App" { "" } else { "pub " }),
                format!("fn {name}("),
            );
            // A generic fn is spelled `fn name<`.
            let generic = public.replace(&format!("{name}("), &format!("{name}<"));
            assert!(
                src.contains(&public) || src.contains(&generic) || (ty == "Core" && name == "env"),
                "{}: no `{public}` in {ty}'s sources{}",
                d.rust,
                if src.contains(&any) {
                    " (a private fn is)"
                } else {
                    ""
                }
            );
        }
    }

    /// The table is one row per verb, and a `No` says why in a sentence
    /// rather than in a word — the reasons are what ADR 0020 said a table
    /// would be made of, and the point of building one.
    #[test]
    fn rows_are_unique_and_every_no_has_a_reason() {
        let mut seen = std::collections::BTreeSet::new();
        for d in DOORS {
            assert!(seen.insert(d.rust), "{} is two rows", d.rust);
            assert!(!d.doc.is_empty(), "{} has no doc", d.rust);
            for (binding, cell) in [("C", d.c), ("Node", d.node), ("Lua", d.lua)] {
                match cell {
                    Is(name) => assert!(
                        !name.is_empty() && !name.contains(' '),
                        "{} in {binding}: {name:?} is not a name",
                        d.rust
                    ),
                    As(how) | No(how) => assert!(
                        how.len() >= 12,
                        "{} in {binding}: {how:?} is not a reason",
                        d.rust
                    ),
                }
            }
        }
    }

    /// The C column's spellings are the header's: `kui_` and snake case.
    /// Node's are camelCase, optionally under one of the two classes;
    /// Lua's snake case. A cell in the wrong column's spelling is a pasted
    /// row.
    #[test]
    fn cells_are_spelled_in_their_bindings_case() {
        let snake = |s: &str| {
            s.bytes()
                .all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
        };
        for d in DOORS {
            if let Is(c) = d.c {
                assert!(
                    c.starts_with("kui_") && snake(c),
                    "{}: C cell {c:?}",
                    d.rust
                );
            }
            if let Is(n) = d.node {
                let n = n
                    .strip_prefix("Ctx.")
                    .or_else(|| n.strip_prefix("KuiWindow."))
                    .unwrap_or(n);
                assert!(
                    !n.contains('_') && n.starts_with(|c: char| c.is_ascii_lowercase()),
                    "{}: Node cell {n:?}",
                    d.rust
                );
            }
            if let Is(l) = d.lua {
                assert!(snake(l), "{}: Lua cell {l:?}", d.rust);
            }
        }
    }
}
