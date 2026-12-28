//! The ABI handshake: the version a host compares, and the size-led
//! `[out]` structs the library writes no further into than the host
//! reserved. `include/kui.h` mirrors the structs in `types`; `abi_parity`
//! pins the two at build time.

// ---------------------------------------------------------------------------
// ABI version, and who is allowed to write which struct
//
// `include/kui.h` is hand-mirrored from the `repr(C)` structs below, and
// `mod abi_parity` settles the two at build time — but only for a host
// compiled against the header it links against. Nothing settles an old
// *binary* against a new library, and the two directions are not equally
// forgiving:
//
// - **[in]** — the host allocates and fills it, the library reads it:
//   `KuiSpec`, `KuiSizing`, `KuiKeyframe`, `KuiEnter`, `KuiTextStyle`,
//   `KuiSpan`, `KuiPlay`, `KuiAudio`, `KuiWindowConfig`, `KuiTheme` (which
//   `kui_theme_set` reads, and `kui_theme` writes — so it is bound by the
//   stricter [out] rule below). Appending a field is a bump. The note
//   here used to say the opposite — "the library reads no further than
//   the host wrote" — and the library never did: `kui_open` copies
//   `*spec`, `window_config_of` reads every field, so a host built
//   against the shorter `KuiSpec` had the appended field read from
//   whatever followed its struct on the stack, a garbage `KuiStr` in
//   `tooltip`'s case. Only a host-written `size` could make an append
//   safe, and [in] structs carry none — a `size` on every `KuiSpec`
//   literal was the tax declined below — so they are held to the one rule
//   with everything else. The array-shaped ones (`KuiSpan`,
//   `KuiMenuItem`) were bumps already, for the stride (ABI 8, ABI 13).
// - **[out]** — the host allocates it, the library writes it: `KuiEvent`,
//   `KuiDrawData`, `KuiTextMetrics`, `KuiScrollGeometry`, `KuiTextHit`,
//   `KuiCaretRect`, `KuiWindowCommand`, `KuiTheme`. Appending a field
//   here is memory corruption at a host that has not recompiled — it
//   reserved the shorter struct and the library writes the longer one — so
//   each of these leads with `size`, which the host sets to its own
//   `sizeof`. [`write_out`] writes no further than that, which turns the
//   append back into a compatible change.
// - **[out-array]** — the host allocates an array, the library fills up to
//   `cap` of its elements: `KuiAccessNode`, `KuiAccessRun`, `KuiWarning`,
//   `KuiAudioCommand`, `KuiAnnouncement`, `KuiSystemFont`. A `size` field
//   cannot save these. The library strides by its own `size_of`, so
//   element 1 lands past the host's element 1 whatever element 0 says,
//   and the damage is done before any in-band handshake could be read.
//   Growing one of these means adding an
//   explicit stride parameter — a source break every host sees — and
//   bumping `KUI_ABI_VERSION`.
// - **[lib]** — the library allocates it and the host reads it: `KuiQuad`,
//   through `KuiDrawData.quads`. The same stride problem, mirrored: the
//   host walks the array with its own `sizeof`. Read-only, so it misreads
//   rather than corrupting, but it misreads every quad after the first.
//   Growing it bumps the version.
//
// `KuiStr` is the exception: it crosses in both directions (`kui_edit_text`
// and `kui_value_as_str` write one) and its layout is frozen at (ptr, len).
// `KuiEvent` is also handed to `kui_run`'s `on_event` as a library-owned
// `*const KuiEvent`; a single struct behind a pointer is safe to append to,
// since the host reads only the prefix it knows, so it is the [out] use
// above that constrains the type.

/// The ABI this build implements, returned by [`kui_abi_version`].
///
/// `KUI_ABI_VERSION` in `include/kui.h` is the one a host compiled
/// against. A host compares the two for equality before its first other
/// call: the mismatch to catch is a newer library against an older host,
/// which corrupts memory rather than merely missing a feature.
///
/// The number bumps whenever the layout of any struct the header declares
/// changes (`[in]`, `[out]`, `[out[]]` or `[lib]`, appends included) and
/// whenever an existing function's signature changes. It does not bump for
/// a new function: a host that does not call one is unaffected, and one
/// that does fails to link. It bumps per change, not per release, so the
/// log below lists breaks, not published versions; skipped numbers are
/// normal and cost a host nothing. The same log is kept in the
/// `-- ABI version --` block of `include/kui.h`, which is the copy a C
/// host reads.
///
/// - ABI 4: `KuiEvent` gains `window`, the first append to an `[out]`
///   struct; a host that sets `size` needs no source change.
/// - ABI 5: multi-window. `kui_take_window_commands`'s `uint32_t` array
///   became the `KuiWindowCommand` struct behind `kui_take_window_command`,
///   and `kui_env_set_window` leads with the window id.
/// - ABI 6: `KuiWindowCommand` gains `width` and `height` for
///   `KUI_CMD_SET_SIZE`.
/// - ABI 7: popups. `KuiWindowConfig` gains the four `anchor_*` floats and
///   `KuiWindowCommand` appends `owner`. Because the command embeds the
///   config by value, an un-recompiled host's reservation is refused
///   rather than short-written: its drain loop sees an empty queue.
/// - ABI 8: `KuiSpan` gains `bg`; spans travel as an array, so the stride
///   moved.
/// - ABI 9: `KuiDrawData` gains `fragments`, `fragment_count` and `time`.
/// - ABI 10: `KuiEvent` gains `reply_sink`, so a plugin linked against a
///   different copy of this library still reaches its host's `kui_reply`.
/// - ABI 11: the clip left `KuiQuad` for an index into `KuiDrawData.clips`;
///   read `dd.clips[q.clip]` where you read `q.clip`. Entry zero clips
///   nothing.
/// - ABI 12: `kui_cells` gains `origin_line` (a signature change; pass 0
///   to keep what you had).
/// - ABI 13: `KuiMenuItem` gains `checked`; an array element, so the
///   stride moved.
/// - ABI 14: `KuiDrawData` gains `textures` and `texture_count`, and
///   `KUI_QUAD_TEXTURE` is a new quad kind.
/// - ABI 15: `KuiFragmentDraw` gains `image_source`, `image_texture` and
///   `image_uv`. Also new, with no break of their own: `KuiMetrics`,
///   `KuiColorToken`, `KuiLengthToken`, `KuiColorOp`, `KuiDerivedToken`
///   and their functions.
/// - ABI 16: `kui_run_with` takes a `KuiRunConfig` as its third argument
///   (a signature change); `kui_run` is unchanged. From here on an `[in]`
///   append bumps too, since the library reads the whole struct.
/// - ABI 17: `underline_color` and `underline_style` on `KuiTextStyle` and
///   `KuiSpan`, `ul` on `KuiCell`.
/// - ABI 18: `on_drop` and `drop_bg` on `KuiSpec`, with the file-drag
///   input functions, `kui_set_devtools_tab`, `kui_devtools_current_tab`,
///   `kui_on_teardown`, `kui_set_icon`, `kui_select`, `KUI_TABLE` and
///   `KUI_VALUE_CARET_SOLID`.
/// - ABI 19: `float_clip`, `aspect_ratio`, `mixed`, `value_step` and
///   `on_change` on `KuiSpec`; `frame_latency` on `KuiRunConfig`; the
///   stock controls, the file dialogs, `kui_host_rect`, `kui_system_fonts`
///   and the `KUI_SPACE_*` / `KUI_BASELINE` alignments.
/// - ABI 20: `pixel_snap`, `keep_focus`, `on_focus`, `rules`, `rule_w`,
///   `on_button`, `buttons`, `overscroll` and `scroll_axes` on `KuiSpec`
///   (64-bit size 648); `bg_radius` on `KuiSpan`.
/// - ABI 21: `modifier_keys` on `KuiSpec`; the `kmods` word of
///   `kui_input_key_down` and its siblings also carries `KUI_KLOCK_*` and
///   `KUI_KLOC_*` bits.
/// - ABI 22: `min_w_size`, `max_w_size`, `min_h_size` and `max_h_size` on
///   `KuiSpec` (64-bit size 680); `KuiSizing` takes `KUI_CALC`.
/// - ABI 23: `bounce` on `KuiSpec` (64-bit size 688); `KUI_EASE_SMOOTH`
///   and `KUI_EASE_SNAPPY` are new easings.
/// - ABI 24: `kui_polyline`, `kui_path` and `kui_path_d` take a `dash`
///   (signature changes): five floats, or NULL for a solid stroke.
///   `gradient` on `KuiSpec` (64-bit size 696), with `KuiGradient` and
///   `KuiGradientStop`.
/// - ABI 25: `scroll_mods` on `KuiSpec` (64-bit size 704). Still 25 with
///   `kui_input_open`, `kui_set_ime_off` and `kui_ime_off_get`, new
///   functions.
/// - ABI 26: `backdrop_blur` on `KuiSpec` (into the tail padding: the
///   64-bit size stays 704) and the
///   `KUI_QUAD_BACKDROP` quad kind (backlog F129); `submenu` and
///   `submenu_count` on `KuiMenuItem`, an array element, so the stride
///   moved (backlog F128); `backdrop` on `KuiRunConfig` (backlog F126).
///   New functions with them: `kui_ctx_backdrop`, the menu path readers
///   and `kui_activate_menu_path` / `kui_activate_menu_bar_path`.
///   `family`, `size` and `font` on `KuiSpan` with `KUI_SPAN_FAMILY`, a
///   span's own face and size — an array element, so its stride moved
///   (64-bit 56).
/// - ABI 27: `KuiClip` gains `transform`, `inner` and `inner_radius`
///   (ADR 0043) — a `[lib]` array element, so its stride moved (80
///   bytes); `KuiSpec` appends `rotate`, `scale`, `pivot_set`, `pivot_x`,
///   `pivot_y` and `iterations` (64-bit 744), and holds `KuiEnter` twice
///   by value (`enter`, `exit`), so its fields after `enter` move by 8 and
///   after `exit` by 16; `KuiKeyframe` and `KuiEnter` append
///   `rotate` and `scale` with `KUI_KF_ROTATE` / `KUI_KF_SCALE` and
///   `KUI_ENTER_ROTATE` / `KUI_ENTER_SCALE` — array elements, so their
///   strides moved (48 for `KuiEnter`); `KuiKeyframe` also appends `dx`
///   and `dy` with `KUI_KF_OFFSET`, a stop's position (backlog F132), to
///   52.
/// - ABI 28: `titlebar` on `KuiRunConfig`, a `KUI_TITLEBAR_*` (backlog
///   W22): how tall the macOS titlebar is under `KUI_CHROME_CUSTOM`.
/// - ABI 29: `bold` on `KuiTextStyle`, into its tail padding (backlog
///   F150): the family's bold on a whole text or an editor.
/// - ABI 30: `replay` on `KuiMenuItem`, into the padding before `submenu`
///   (backlog F151): a row that plays its chord, with
///   `KUI_MENU_ITEM_REPLAY`.
/// - ABI 31: `over_siblings` appended to `KuiSpec` (752 bytes on 64-bit, from
///   744): the node paints after its siblings.
/// - ABI 32: `initial_letter` on `KuiTextStyle` (backlog F164), which
///   grows to 80 on 64-bit: the first letter as a drop cap. Still 32 with
///   `KUI_EDIT_SECURE` and `KUI_ROLE_PASSWORD_INPUT`, new constants
///   (backlog F167): no struct moved. And with `kui_set_app_id`
///   (backlog F172), a new function.
/// - ABI 33: an event arrives as the message its handler declared (ADR
///   0047). `KuiSpec` appends `on_submit`, `on_cancel`, `on_boundary`,
///   `on_menu` and `on_selection_range` (792 bytes on 64-bit, from 752);
///   `KuiEvent` appends `event`, the envelope's event kind, now that the
///   payload no longer says it; `KUI_EDIT_VALUE`, a new constant, makes
///   `kui_text_edit`'s `initial` the editor's value; and
///   `kui_text_input_with` and `kui_select_with`, new functions. With ADR
///   0048 there are no root events: the window's own events arrive as the
///   messages `kui_root_with` declares in a new `KuiWindowEvents`, a
///   declared window's lifecycle as `kui_window_declare_with`'s and a
///   menu-bar choice as `kui_menu_bar_with`'s, three new functions.
/// - ABI 34: `KUI_TURNED`, a bit in `kui_path`'s and `kui_path_d`'s
///   `fill_rule`: the path turns, so a `rotate` of 0 is declared (backlog
///   RG121). No struct moved; an older library would read the bit as a
///   fill rule. Also new, with no break of their own (ADR 0049):
///   `KuiFamilyToken`, `kui_tokens_families` and `kui_token_family`.
/// - ABI 35: `reveal_on_hover` appended to `KuiSpec` (800 bytes on
///   64-bit, from 792): the node is drawn only while its row is hovered
///   or focus is inside it (ADR 0051). New with it, moving no struct:
///   `kui_checkbox_with`, `kui_radio_with` and `kui_switch_with`, a stock
///   toggle with its label's line breaking (backlog F184), and
///   `kui_menu_bar_standard_menus` and `kui_menu_bar_has_standard_menus`,
///   the platform's standard menus kept beside a declared bar (ADR 0052).
/// - ABI 36: `floats_in_order` added to `KuiSpec` in the tail padding
///   after `reveal_on_hover` (still 800 bytes on 64-bit): the floats under
///   the node paint in tree order (ADR 0053).
/// - ABI 37: `width`, `height` and `rgba` appended to `KuiMenuAction` (64
///   bytes on 64-bit, from 48) for `KUI_MENU_ACTION_SET_CLIPBOARD_IMAGE`,
///   a picture for the clipboard, which `kui_set_clipboard_image` and
///   `kui_capture_to_clipboard` queue (ADR 0055). With it, moving no
///   struct: `KUI_QUAD_GROUP_BEGIN` and `KUI_QUAD_GROUP_END`, a faded
///   subtree drawn as one picture, after `kui_set_opacity_groups` (ADR
///   0056). Still 37 with the recording's functions and the runner's
///   waker (ADR 0058), the opaque `KuiWaker`: new functions, no struct;
///   and with `kui_show_in_folder`, `kui_open_external` and
///   `KUI_MENU_ACTION_SHOW_IN_FOLDER` (backlog F203), new functions and a
///   new kind whose path rides in `text`.
/// - ABI 38: `on_range` appended to `KuiSpec` (808 bytes on 64-bit, from
///   800): the data rows in a node's view, as its message (ADR 0065). New
///   with it, moving no struct: `kui_theme_set_pair`, `kui_theme_derive`
///   (ADR 0061), `kui_tokens_load_dtcg`, `kui_tokens_dtcg_error` (ADR
///   0062), `kui_svg` (ADR 0063), `kui_component`, `kui_children`,
///   `kui_emit`, the optional `kui_ext_components` export (ADR 0060), and
///   the channel's builder and readers (ADR 0065).
/// - ABI 39: slots folded into components (ADR 0067). Gone: `kui_slot`,
///   `kui_slot_kept`, `kui_slot_replay`, `kui_slot_fill`, the
///   `KUI_SLOT_*` codes (`kui_component` answers `KUI_FILL_*`), `kui_reply`
///   and the `kui_ext_slots` export; `kui_slot_name` / `_namespace` /
///   `_params` renamed `kui_instance_*`; `kui_devtools_tab` takes a
///   component and its props. No struct moved by the fold. Then, in the
///   same ABI, the new slot (ADR 0067): `kui_slot`, the optional
///   `kui_ext_contributions` export with its `KuiContribution` rows,
///   `kui_instance_slot`, and `from` appended to `KuiEvent` (80 bytes on
///   64-bit, from 64): the provider that raised a component event. And
///   `row_index`, `column_index`, `row_count` and `column_count` appended
///   to `KuiAccessNode` with their `KUI_ACCESS_HAS_*` bits and
///   `KUI_ACCESS_CELLS_FOCUS` (ADR 0070); and
///   `focus_ring` appended to `KuiSpec` (816 bytes on 64-bit, from 808),
///   the core focus ring's colour (backlog C93), then `min_column`,
///   `hidden`, `on_query` and `when` (840 bytes; ADR 0069), then
///   `on_typeahead` and `active_index` (856 bytes; ADR 0070,
///   `kui_answer_typeahead` answering the first), then
///   `essential_motion` (864 bytes; backlog C107), then `dx` and `dy`
///   (backlog C105) and `opens_on_press` (backlog C108), 872 bytes, then
///   `on_item_key` (880 bytes; backlog C120), then `text_color` (888
///   bytes; backlog C130), then `float_escape` into the tail padding (888
///   bytes still; ADR 0074, which stops reading `float_clip`), with
///   `kui_tab_moves_focus` (backlog C99), `kui_is_group_hovered` and
///   `kui_is_group_pressed` (backlog C92), `kui_focus_item` (backlog
///   C125) and `kui_scale` (backlog C127), new functions.
/// - ABI 40: `bg_pad` appended to `KuiSpan` (64 bytes on 64-bit, from
///   56; spans travel as an array, so the stride moved): a background's
///   padding past its glyphs (backlog F227). And `kui_open_menu_with` with
///   `KUI_MENU_IN_WINDOW` (backlog F210), a new function, which came
///   after alpha.68 at 39. And `kui_set_clipboard_files` with
///   `KUI_MENU_ACTION_SET_CLIPBOARD_FILES` (backlog F247), moving no
///   struct.
/// - ABI 41: a stretch (`scaleX` / `scaleY`, backlog C149; ADR 0043's
///   2026-10-28 amendment). `KuiClip` inserts `stretch` (sx, sy, shear)
///   after `transform`, 23 words from 20; `KuiKeyframe` and `KuiEnter`
///   append `scale_x` and `scale_y` with `KUI_KF_SCALE_X` / `_Y` and
///   `KUI_ENTER_SCALE_X` / `_Y` (60 and 56 bytes); `KuiSpec` appends
///   `scale_x` and `scale_y` (912 bytes on 64-bit, from 888, its two
///   `KuiEnter`s grown by 8 each).
/// - ABI 42: for a host that draws the UI over a world of its own
///   (backlog F233-F239). `KuiSpec` appends `host_hit` (920 bytes on
///   64-bit, from 912) with `KUI_HOST_HIT_*`; `kui_hit`,
///   `kui_pointer_wants` and `kui_keyboard_wants` are new functions.
///   `KuiDrawData` appends `bounds` (152 bytes on 64-bit, from 136).
///   `kui_ctx_new_in`, a context in another's session, is new. Still 42
///   with `KUI_ROLE_PROGRESS` and `KUI_ROLE_METER`, new constants appended
///   to the roles, and `kui_progress`, a new function (backlog F267): no
///   struct moved.
/// - ABI 43 adds `KuiSpec.track_layout` in the 64-bit tail padding.
///   Recompile and zero-initialize the field to keep the default.
/// - ABI 44 appends `KuiSpec.keep_keyboard` (928 bytes on 64-bit, from
///   920). Recompile hosts and zero-initialize it for the default.
/// - ABI 45 appends `checked_set` and `multiselectable` to `KuiSpec`
///   (936 bytes on 64-bit). Recompile and zero-initialize for defaults.
pub const KUI_ABI_VERSION: u32 = 45;

/// The ABI version this library implements ([`KUI_ABI_VERSION`]), for a
/// host to compare for equality with the `KUI_ABI_VERSION` of the header
/// it compiled against, before its first other call.
///
/// A host loads whatever `libkui_ffi` the system hands it, and a newer
/// library writing a longer struct into an older host's shorter one is
/// silent memory corruption, not a crash; this check is the only way to
/// catch it.
#[unsafe(no_mangle)]
pub extern "C" fn kui_abi_version() -> u32 {
    KUI_ABI_VERSION
}

/// Bytes through the end of field `$f` (of type `$t`) in `$ty`: what a
/// caller must have reserved to hold the fields up to and including it.
///
/// Used to state each `[out]` struct's ABI-1 layout without writing a number
/// down — `usize` and pointer widths differ per target — and without
/// tracking future growth, which is the point: appending a field never
/// moves the last ABI-1 field, so the floor stays put.
macro_rules! abi_through {
    ($ty:ty, $f:ident, $t:ty) => {
        (std::mem::offset_of!($ty, $f) + std::mem::size_of::<$t>()) as u32
    };
}

/// A struct the library writes into memory the **caller** reserved.
///
/// Each leads with `size`, set by the caller to the `sizeof` of its own
/// copy, so the library can write no further than the caller's reservation
/// and a later appended field costs an un-recompiled host nothing. `[in]`
/// structs carry no `size`: a field on every `KuiSpec` literal would be a
/// tax on every builder call, so an `[in]` append is an ABI bump instead.
///
/// # Safety
///
/// The implementor must be `repr(C)` with `size: u32` as its first field,
/// so that reading the first four bytes behind a `*mut Self` reads the
/// caller's reservation and nothing else.
pub(crate) unsafe trait OutParam: Sized {
    /// This struct's layout in ABI 1, where the handshake starts, measured
    /// through its last ABI-1 field. A caller reserving less than this
    /// predates the handshake entirely, so the call refuses rather than
    /// guessing what the bytes mean.
    const ABI_V1_SIZE: u32;

    /// Where the library records how many bytes it filled.
    fn size_mut(&mut self) -> &mut u32;
}

/// Whether `out` is a reservation this library can write into: non-NULL,
/// and at least the ABI-1 layout.
///
/// Separate from `write_out` so a call can refuse *before* it moves any
/// state — `kui_poll_event` must not pop an event it then cannot deliver.
pub(crate) fn out_accepts<T: OutParam>(out: *mut T) -> bool {
    if out.is_null() {
        return false;
    }
    // `size` leads the struct (the trait's safety contract), so this reads
    // the caller's reservation without assuming the rest of it is there.
    // The caller must have set it; an uninitialized `size` is the one thing
    // this cannot catch, which is why the header leads with the
    // KUI_*_INIT initializers rather than describing the field.
    let reserved = unsafe { out.cast::<u32>().read() };
    reserved >= T::ABI_V1_SIZE
}

/// Writes `value` into `out`, clipped to what the caller reserved, and
/// reports how many bytes that was in `out`'s own `size`.
///
/// Returns false — writing nothing — when `out_accepts` refuses. Growth
/// is append-only by the note above, so "the fields that fit" is exactly
/// "the first `n` bytes", and the `size` written back is stable under
/// repetition: a poll loop reusing one struct clamps to the same `n` every
/// time round.
pub(crate) fn write_out<T: OutParam>(out: *mut T, mut value: T) -> bool {
    if !out_accepts(out) {
        return false;
    }
    let reserved = unsafe { out.cast::<u32>().read() } as usize;
    let n = reserved.min(std::mem::size_of::<T>());
    *value.size_mut() = n as u32;
    unsafe {
        std::ptr::copy_nonoverlapping((&raw const value).cast::<u8>(), out.cast::<u8>(), n);
    }
    true
}
