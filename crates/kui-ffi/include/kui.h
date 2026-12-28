/* kui C API — see crates/kui-ffi/src/ for the implementation (types.rs
 * mirrors these structs; each kui_* function's module is named for its
 * concern).
 *
 * Conventions:
 *  - Strings are UTF-8 (ptr, len) pairs; use KUI_STR("literal").
 *  - KuiValue* from kui_value_* constructors is owned by you until passed to
 *    a function documented as consuming it (on_click args, map_set values).
 *  - Event payloads from kui_poll_event are borrowed: valid until the next
 *    poll on the same context. Payloads inside callbacks are borrowed for the
 *    duration of the callback.
 *  - Coordinates are logical pixels; draw data comes back in physical pixels.
 *  - Every struct below is marked [in], [out], [out[]] or [lib], which says
 *    who allocates it and who writes it. Read "Who writes what" first.
 */
#ifndef KUI_H
#define KUI_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <string.h>

#ifdef __cplusplus
extern "C" {
#endif

/* -- ABI version ----------------------------------------------------------
 *
 * KUI_ABI_VERSION is the ABI this header describes; kui_abi_version() is the
 * one the library you actually loaded implements. They are settled against
 * each other at build time only if you built both, which a host that links
 * a shared libkui_ffi did not. Check them once, before anything else:
 *
 *     if (kui_abi_version() != KUI_ABI_VERSION) {
 *         fprintf(stderr, "libkui is ABI %u, this build wants %u\n",
 *                 kui_abi_version(), KUI_ABI_VERSION);
 *         return 1;
 *     }
 *
 * Equality, not >=: the mismatch this exists to catch is a *newer* library
 * against an older host, which is the direction that corrupts memory rather
 * than merely missing a feature.
 *
 * The number bumps when the layout of any struct below changes - [in],
 * [out], [out[]] or [lib], in any way, appended fields included - and
 * when an existing function's signature changes (ABI 12, ABI 16). It does
 * not bump for a new function: a host that does not call one is
 * unaffected, and one that does fails to link, which is loud.
 *
 * Until 2026-09-14 this block exempted an [in] append: "the library only
 * reads those, so a host that predates the field passes a shorter struct
 * and gets the zeroed default". The library does no such thing. It reads
 * the whole struct - kui_open copies *spec, kui_window_declare reads
 * every field of its config - so a host that reserved the shorter
 * KuiSpec had the new field read from whatever followed it on its stack:
 * for a KuiStr, a pointer of garbage, dereferenced when its length was
 * not zero. A size the host writes is what makes an append safe, and only
 * the [out] structs carry one; a `size` on every KuiSpec literal was a
 * tax declined on purpose, so the rule is one for every struct: an [in]
 * append is a recompile - which every host in this tree did anyway,
 * having always been built against the header it linked. The appends
 * KuiSpec, KuiTextStyle and KuiAudio took after ABI 9, 11, 13, 14 and 15
 * went without a bump under the old rule; they are behind ABI 16 now, so
 * a host that checks the number is served from here on.
 *
 * It bumps per change, not per release, so what follows is a log of breaks
 * and not a list of published versions. 1 through 5 all came and went
 * between two releases and no release carried any of them; 6 is the first
 * number a release shipped with. A gap is normal, and a number you never saw
 * published is one nothing was published against. It costs you nothing,
 * because the check above is equality: you compare your header's number
 * with the library you loaded, and never reason about the distance between
 * two. The entries below are kept so a host crossing several bumps at once
 * can read what each of them changed. The same log lives beside the
 * constant it describes, in crates/kui-ffi/src/abi.rs; a bump writes an
 * entry in both, and this is the copy a C host reads.
 *
 * ABI 4 was the first bump to append to an [out] struct: KuiEvent gained
 * `window`. If you set `size` (KUI_EVENT_INIT does) you need no source
 * change for it - the library writes the prefix your build reserved and
 * stops. The version still bumps, because a host that skipped this check
 * would otherwise get that short write without ever having asked for it.
 *
 * ABI 5 is multi-window, and its
 * two breaks are source breaks you see at compile time: the uint32_t array
 * kui_take_window_commands filled became the KuiWindowCommand [out] struct
 * kui_take_window_command pops (a command now names its window, and an
 * open carries a config), and kui_env_set_window leads with the window id.
 * Edit the drain loop and the env call; nothing else changes meaning.
 *
 * ABI 6 appends width/height to KuiWindowCommand, for the KUI_CMD_SET_SIZE
 * kui_set_window_size queues. Set `size` (as
 * KUI_WINDOW_COMMAND_INIT does) and you need no source change: the library
 * writes the prefix your build reserved and stops. Nor can the new verb
 * reach a host that never calls kui_set_window_size - only that call
 * produces it. The version bumps for the host that skipped this check.
 *
 * ABI 7 is the popup: KuiWindowConfig gains the four
 * anchor_* floats a popup is placed against, and KuiWindowCommand appends
 * owner. This is the first growth `size` cannot absorb (ABI 11 is the
 * second), and it is worth knowing why: KuiWindowCommand embeds a
 * KuiWindowConfig by value, so appending inside the config moves
 * everything after it and lifts the floor kui_take_window_command will
 * accept past the whole size of the ABI-6 struct. A binary that was not
 * recompiled is refused rather than short-written - its drain loop sees
 * an empty queue instead of its windows - so this is the release where
 * checking kui_abi_version() first is the difference between a message
 * and a mystery. Recompile and nothing in your source changes.
 *
 * ABI 8 appends bg to KuiSpan. An [in] struct, but one that
 * travels as an array - kui_rich_text and kui_measure_rich_text take
 * `const KuiSpan *spans, size_t span_count` - so the append moved the
 * stride, and a binary that was not recompiled would hand the library
 * elements it reads at the wrong places. Recompile and nothing in your
 * source changes; a zeroed bg is none.
 *
 * ABI 9 appends fragments, fragment_count and time to KuiDrawData, for
 * the fragment element. KuiDrawData leads with `size`, so this
 * is the compatible kind of append: set it (as KUI_DRAW_DATA_INIT does)
 * and the library writes the prefix your build reserved and stops, so a
 * host that reserved through atlas_epoch keeps drawing frames and never
 * sees the three new fields. It has nothing to miss either, unless it
 * asked - only kui_fragment_add and kui_fragment produce a
 * KUI_QUAD_FRAGMENT quad, and a plugin that calls them on your context is
 * one whose kui_ext_abi the host already matched against this same
 * number. The version bumps for the host that skipped the check.
 *
 * ABI 10 appends reply_sink to KuiEvent, and it is the one entry here
 * that does not bump for the host's sake: another size-led [out] append,
 * so a host reserving the ABI-9 layout keeps polling correctly and simply
 * never sees the field - which is right, because the field is not for a
 * host to read. The bump is for the other side of an extension. kui_reply
 * used to find its sink in a thread_local, which is one sink per copy of
 * this library in the process, and a plugin does not always share the
 * host's copy - on Windows it cannot, since a DLL may not leave kui_reply
 * undefined and resolve it from the executable the way ELF does, and
 * every reply then landed in a list nobody read. The sink now travels on
 * the event as a pointer into the copy that opened it. No plugin's source
 * changes; a plugin binary built against ABI 9 must not be handed an
 * ABI 10 event, and kui_ext_abi is where that is refused.
 *
 * ABI 11 takes the clip off KuiQuad and puts it behind an index into the
 * new KuiDrawData.clips. This is the second growth `size` cannot absorb
 * (ABI 7 was the first), for the other reason: KuiQuad is [lib], an array
 * you stride with your own sizeof, so KuiDrawData's handshake says
 * nothing about its elements. The struct got 28 bytes shorter and every
 * field after `kind` moved, which a binary that was not recompiled reads
 * as garbage from quad 1 onward whatever quad 0 looked like - read-only
 * garbage, so it draws nonsense rather than corrupting anything, and
 * nothing refuses the frame the way an [out] reservation too small to
 * write is refused. kui_abi_version() is the whole of the warning here.
 * The break buys its keep: the clip was a rect and four radii carried on
 * a struct written once per quad and then walked again by the fade pass,
 * by the backend's upload and by the previous frame `depart` keeps, for a
 * value nearly every quad of a frame shares. Your source changes in one
 * place - read dd.clips[q.clip] where you read q.clip and q.clip_radius;
 * entry zero clips nothing, so there is no null case.
 *
 * ABI 12 appends origin_line to kui_cells: the
 * absolute line a grid's row 0 is, so a terminal's selection keeps its
 * ends across a scroll. This is the case the rules above do not cover -
 * not an [out] struct's layout, not an [in] struct's append, not a new
 * function, but an existing function's *signature*. A host that does not
 * recompile passes one argument too few and the library reads whatever is
 * in that register, which is exactly the silent failure the version check
 * exists to turn into a message. Recompile and pass 0 to keep what you
 * had.
 *
 * ABI 13 appends `checked` to KuiMenuItem (the menu bar): a row
 * that is a setting rather than a command draws a checkmark. An [in]
 * struct, which the rule as it then stood exempted - but this one
 * travels as an ARRAY, so the append moves the stride and every row after
 * the first is read from the wrong bytes. Same reason ABI 8 bumped for
 * KuiSpan. Recompile; a zeroed tail is `checked = 0`, which is what every
 * row had before.
 *
 * ABI 14 appends `textures` and `texture_count` to KuiDrawData for
 * texture-backed images - an [out] append the size handshake
 * covers, so a host reserving the ABI-13 layout keeps working and never
 * sees a KUI_QUAD_TEXTURE quad's side entry (it draws that quad as a solid,
 * wrongly and harmlessly, as a pre-segment host draws a segment). The bump
 * is for KUI_QUAD_TEXTURE itself: a ninth kind a host's own renderer may
 * want to refuse by version rather than meet by surprise.
 *
 * ABI 15 appends image_source, image_texture and image_uv to
 * KuiFragmentDraw, for the fragment image input (kui_fragment_with). An
 * ARRAY element again, so the append moves the stride - the KuiSpan and
 * KuiMenuItem exception, for the same reason. Recompile; a host that never
 * reads `fragments` has nothing to change, and one that does now has a
 * texture to bind for a draw whose image_source says so. The same version
 * adds KuiMetrics with kui_metrics / kui_metrics_set (a new [out] struct,
 * no bump of its own), and, still at 15, KuiColorToken / KuiLengthToken
 * with kui_tokens_set, kui_token_color and kui_token_length (two new [in]
 * arrays and three functions - nothing the library writes moved).
 * Still at 15: KuiColorOp / KuiDerivedToken with kui_tokens_derive - two
 * more [in] arrays and one function. And still at 15, the
 * verb table's C column: kui_cell_selection, kui_set_inspect,
 * kui_nodes, kui_devtools, kui_devtools_dock, kui_set_devtools_theme and
 * kui_set_devtools_legend - seven functions, no struct.
 *
 * ABI 16 gives kui_run_with a KuiRunConfig: a third
 * argument, between the title and the view. The struct is new, so no
 * layout a host had moved; the bump is ABI 12's case again - an existing
 * function's *signature* - since a host that did not recompile passes one
 * argument too few and the library reads its view callback out of the
 * register the config should be in. The same number stands over the
 * rule change above: an [in] append bumps from here on. Recompile: kui_run is unchanged, and
 * kui_run_with(ctx, title, NULL, view, on_event, user) is what the five-
 * argument call was.
 *
 * ABI 17 appends the underline's own colour and shape to KuiTextStyle and
 * KuiSpan (underline_color, underline_style) and `ul` to KuiCell - three
 * [in] appends under the withdrawn rule, two of them array elements whose
 * stride moved. Recompile; a zeroed field is what the struct meant before.
 *
 * ABI 18 appends on_drop and drop_bg to KuiSpec for the drop zone - the
 * first [in] append under the amended rule: the library reads
 * the whole struct, so a host that did not recompile would have the two
 * read from past its end. Recompile; a zeroed tail is no zone and no
 * colour. The same version adds kui_input_drag_files, kui_input_drop_files,
 * kui_input_drag_cancel, kui_is_drop_target and kui_drop_target - five
 * functions, nothing the library writes moved. Still at 18:
 * kui_set_devtools_tab and kui_devtools_current_tab - two functions, no
 * struct - kui_on_teardown and kui_set_icon, two more, kui_select (a
 * widget function),
 * KUI_TABLE (a value of a field KuiSpec already had) and
 * KUI_VALUE_CARET_SOLID (a bit in value_set) - nothing a host had laid
 * out moved for any of the three.
 *
 * ABI 19 appends float_clip to KuiSpec: a KUI_FLOAT_PARENT
 * float that sets it takes its parent's clip instead of escaping it. An
 * [in] append under the amended rule, as ABI 18's was. Recompile; a
 * zeroed field is the float that escapes, which is what every float was.
 * Also new under 19, and no break of its own: kui_host_rect, one function
 * writing the KuiLayoutRect it already had.
 * The same bump appends aspect_ratio after it; a zeroed
 * field is no ratio. And mixed, value_step (KUI_VALUE_STEP) and on_change
 * after it for the stock controls, with the functions
 * kui_checkbox, kui_radio, kui_switch, kui_radio_group_open and kui_slider
 * and the flag KUI_ACCESS_MIXED. And KuiRunConfig.frame_latency.
 * KUI_SPACE_BETWEEN,
 * KUI_SPACE_AROUND, KUI_SPACE_EVENLY and KUI_BASELINE are
 * new values of main_align / cross_align, which moved nothing. And the
 * file dialogs: two new [in] structs, KuiFileFilter and
 * KuiFileDialog, with kui_request_files, kui_awaiting_files,
 * kui_take_file_request, kui_file_request_filter and kui_input_files.
 * Still at 19, since nothing a host had laid out moved: KuiSystemFont, a
 * new [out[]] struct, with kui_system_fonts.
 *
 * ABI 20 appends pixel_snap to KuiSpec: a box that sets it is painted with
 * each edge on a whole pixel, so it meets a text's background or another
 * snapped box without a seam. An [in] append; recompile. A zeroed field is
 * the box drawn where layout put it, which is what every box was. The same
 * bump appends keep_focus after it: a press that leaves
 * keyboard focus where it was; zeroed, a press focuses as it did. Then
 * on_focus: focus entering and leaving the node's subtree,
 * as an event; NULL hears nothing. Then rules and rule_w:
 * a table's grid lines; zeroed, none. Then on_button and buttons:
 * the non-primary buttons as events on the node that
 * claims them, captured from press to release; NULL hears nothing, and a
 * zeroed buttons with on_button set claims all three kinds. Then
 * overscroll and scroll_axes: whether a scroll gesture starting over a
 * scroller at its
 * limit goes on to the one around it, and which axes on_scroll takes;
 * zeroed, auto and both. The 64-bit size is 648. Recompile.
 * The same bump appends bg_radius to KuiSpan: a span's
 * background rounded and joined with the ones it meets. On a 64-bit target
 * it takes what was the struct's tail padding, so the stride did not move
 * there, but a host that did not recompile leaves those bytes to chance
 * (on a 32-bit one the stride moved, as ABI 8's did). Recompile; a zeroed
 * field is the square background every span had.
 *
 * ABI 21 appends modifier_keys to KuiSpec: with on_key, the
 * modifier and lock keys arrive as keys of their own, the side in the
 * payload's new `location`; zeroed, a modifier is only ever held, as it
 * was. On a 64-bit target it takes what was the struct's tail padding, so
 * the size stays 648, but a host that did not recompile leaves those bytes
 * to chance (on a 32-bit one the size moved), as ABI 20's bg_radius did.
 * Recompile. The kmods word of
 * kui_input_key_down and its siblings carries two more things in bits that
 * were zero: the lock state (KUI_KLOCK_*) and which of a key's twins it was
 * (KUI_KLOC_*); a host passing only KUI_KMOD_* sends what it sent.
 *
 * ABI 22 appends min_w_size, max_w_size, min_h_size and max_h_size to
 * KuiSpec: a clamp as a size expression, from the new
 * kui_size_* builders or kui_size_parse, resolved by layout against the
 * parent's content box; zeroed, the float clamps hold as they did.
 * KuiSizing takes a fifth tag, KUI_CALC. The 64-bit size is 680. Recompile.
 *
 * ABI 23 appends bounce to KuiSpec: how far a spring overshoots, the one
 * number besides its duration a spring takes. Zeroed, a spring easing
 * keeps its own bounce and a timed one stays timed, as before. The 64-bit
 * size is 688. KUI_EASE_SMOOTH and KUI_EASE_SNAPPY are new values of
 * easing, which moved nothing. Recompile.
 *
 * ABI 24 gives kui_polyline, kui_path and kui_path_d a `dash` argument
 * before spec: five floats - a mark, a gap, a mark, a gap, the offset - or
 * NULL for the solid stroke they drew. Pass NULL and recompile. It also
 * appends gradient to KuiSpec, a pointer to the new KuiGradient: a
 * gradient painted over bg; NULL, as a zeroed spec has it, paints none.
 * The 64-bit size is 696.
 *
 * ABI 25 appends scroll_mods to KuiSpec: the modifiers an on_scroll node
 * is for, as KUI_KMOD_* bits. Zeroed, the handler is asked as before. The
 * 64-bit size is 704. Recompile.
 * Still at 25, since nothing a host had laid out moved: kui_input_open,
 * one function, the documents the OS asked the app to open.
 *
 * ABI 26 appends backdrop_blur to KuiSpec: blur what was drawn beneath
 * the node, inside its rounded box, by this radius; zeroed, none. It
 * fills what was the tail padding, so the 64-bit size stays 704 while the
 * layout moved. KUI_QUAD_BACKDROP is a new quad kind, the blur a
 * renderer applies; a host's own renderer that does not know it draws
 * nothing for it, which leaves the node over an unblurred backdrop.
 * KuiMenuItem appends submenu and submenu_count, the rows a row opens -
 * an array element, so the stride moved (64-bit 72 bytes), as ABI 13's
 * checked moved it. KuiRunConfig appends backdrop, a KUI_BACKDROP_* for
 * what shows through kui_run_with's window. New functions with them:
 * kui_ctx_backdrop, the path readers and kui_activate_menu_path /
 * kui_activate_menu_bar_path. Recompile; a zeroed tail is what every
 * spec, row and config had before. KuiSpan appends family, size and
 * font, a span's own face and size (with the KUI_SPAN_FAMILY flag) - an
 * array element again, so its stride moved, to 56.
 *
 * ABI 27 is a node's turn (docs/adr/0043-a-node-turns-about-its-pivot.md).
 * KuiClip appends transform, inner and inner_radius - twenty words where
 * it was eight, a [lib] array element, so a host that strides
 * KuiDrawData.clips reads the new stride; a renderer that ignores the
 * new words draws a turned subtree upright. KuiSpec appends rotate,
 * scale, pivot_set, pivot_x and pivot_y, and iterations, a keyframe
 * cycle's count (backlog F133). KuiKeyframe
 * and KuiEnter append rotate and scale, with KUI_KF_ROTATE / KUI_KF_SCALE
 * and KUI_ENTER_ROTATE / KUI_ENTER_SCALE, and KuiKeyframe dx and dy with
 * KUI_KF_OFFSET, a stop's position (backlog F132) - array elements, so
 * their strides moved, to 52 and 48. Recompile; a zeroed tail is what
 * every spec, stop and entrance had before.
 *
 * ABI 28 appends titlebar to KuiRunConfig, a KUI_TITLEBAR_*: how tall
 * the macOS titlebar is under KUI_CHROME_CUSTOM, and so where the traffic
 * lights sit (backlog W22). Recompile; zeroed, the window is what it was.
 *
 * ABI 29 appends bold to KuiTextStyle, into its tail padding (the 64-bit
 * size stays 72): the family's bold on a whole text or an editor (backlog
 * F150). Recompile; zeroed, the text is the weight it was.
 *
 * ABI 30 adds replay to KuiMenuItem, into the padding before submenu (the
 * 64-bit stride stays 72): a row that plays its accel where the keyboard
 * is, with KUI_MENU_ITEM_REPLAY (backlog F151). Recompile; zeroed, a row
 * posts its menu event as it did.
 *
 * ABI 31 appends over_siblings to KuiSpec (its 64-bit size goes from 744 to 752):
 * the node and its subtree paint after their siblings, over any they
 * overlap (docs/adr/0046-a-node-over-its-siblings-paints-after-them.md).
 * Recompile; zeroed, a node paints in its tree order as it did.
 *
 * ABI 32 appends initial_letter to KuiTextStyle, which grows to 80 on
 * 64-bit: the first letter as a drop cap that many lines tall (backlog
 * F164). Recompile; zeroed, the text has none. Still 32 with
 * KUI_EDIT_SECURE and KUI_ROLE_PASSWORD_INPUT, new constants (backlog
 * F167): no struct moved.
 *
 * ABI 33: an event arrives as the message its handler declared
 * (docs/adr/0047-an-event-arrives-as-the-message-its-handler-declared.md).
 * A node event's payload is that message, with the event's data in one
 * field named for the event - {kind:"pan", drag:{phase, x, y, dx, dy,
 * parent}} for on_drag = {kind:"pan"} - and no longer {kind:"drag", ...,
 * tag}; a message that is not a map arrives as {tag: msg, drag: ...}, a
 * NULL one as {drag: ...}. So KuiEvent appends `event`, the envelope's
 * event kind, which the payload no longer says. KuiSpec appends on_submit,
 * on_cancel, on_boundary, on_menu and on_selection_range (its 64-bit size
 * goes from 752 to 792): an editor reports only in the messages it
 * declares, and a menu choice reaches only a node that declares on_menu.
 * KUI_EDIT_VALUE, a new flag, makes kui_text_edit's `initial` the
 * editor's value; kui_text_input_with and kui_select_with are new. The
 * "changed" and "access" events are gone. And there are no root events
 * (docs/adr/0048-a-window-declares-the-messages-its-events-arrive-as.md):
 * the events no node declares arrive as messages the app declared where it
 * declares the window - its root's KuiWindowEvents (kui_root_with), its
 * entry in the window set (kui_window_declare_with) and the menu bar
 * (kui_menu_bar_with), three new functions - and as nothing where it
 * declared none. Recompile, and move each handler from the payload's
 * kind to KuiEvent.event and the message's own fields.
 *
 * ABI 34: KUI_TURNED, OR'd into kui_path's and kui_path_d's fill_rule, says
 * the path turns, so a rotate of 0 is declared and keeps the swept box
 * (backlog RG121). No struct moved; a library before 34 would read the
 * bit as a fill rule. Still 34 with KuiFamilyToken, kui_tokens_families
 * and kui_token_family (ADR 0049): a new [in] array and two functions.
 *
 * ABI 35 appends reveal_on_hover to KuiSpec (its 64-bit size goes from 792
 * to 800): the node is drawn only while its row is hovered or focus is
 * inside it (docs/adr/0051-a-node-shown-while-its-row-is-hovered.md).
 * Recompile; zeroed, a node is drawn as it was. New with it, moving no
 * struct: kui_checkbox_with, kui_radio_with and kui_switch_with, a stock
 * toggle whose label takes the line breaking of a KuiTextStyle (backlog
 * F184), and kui_menu_bar_standard_menus and
 * kui_menu_bar_has_standard_menus, a declared bar with the platform's
 * standard menus kept around it
 * (docs/adr/0052-a-declared-bar-beside-the-standard-menus.md).
 *
 * ABI 36 adds floats_in_order to KuiSpec, in what was the tail padding
 * after reveal_on_hover, so the 64-bit size stays 800 while the layout
 * moves: the floats under the node paint in tree order, the last declared
 * on top (docs/adr/0053-floats-under-a-node-paint-in-tree-order.md).
 * Recompile; zeroed, the floats stack in the order they opened as they did.
 *
 * ABI 37 appends width, height and rgba to KuiMenuAction (its 64-bit size
 * goes from 48 to 64) for KUI_MENU_ACTION_SET_CLIPBOARD_IMAGE, a picture
 * for the clipboard, which kui_set_clipboard_image and
 * kui_capture_to_clipboard queue (ADR 0055). Recompile; a host that
 * drains menu actions puts the picture on its clipboard or drops it.
 * With it, moving no struct: KUI_QUAD_GROUP_BEGIN and KUI_QUAD_GROUP_END,
 * a faded subtree drawn as one picture, after kui_set_opacity_groups
 * (ADR 0056).
 * Still at 37, since nothing a host had laid out moved: the recording
 * (ADR 0058) - kui_perf_measuring, kui_span_begin, kui_span_end,
 * kui_perf_measure, kui_perf_count, kui_perf_gauge, kui_perf_mark,
 * kui_request_frame_for, kui_note_wake, kui_set_perf_recording,
 * kui_perf_recording, kui_perf_trace and kui_perf_flush - and the
 * runner's waker, the opaque KuiWaker with kui_waker, kui_waker_wake,
 * kui_waker_wake_at, kui_waker_wake_named, kui_waker_clone and
 * kui_waker_free: new functions, no struct.
 *
 * ABI 38 appends on_range to KuiSpec (its 64-bit size goes from 800 to
 * 808): the data rows in a node's view, as its message (ADR 0065).
 * Recompile; zeroed, a node reports no range. New with it, moving no
 * struct: kui_theme_set_pair and kui_theme_derive (ADR 0061),
 * kui_tokens_load_dtcg and kui_tokens_dtcg_error (ADR 0062), kui_svg
 * (ADR 0063), kui_component, kui_children, kui_emit and the optional
 * kui_ext_components export (ADR 0060), and the channel's builder and
 * readers (ADR 0065).
 *
 * ABI 39 folds slots into components (ADR 0067). Gone: kui_slot,
 * kui_slot_kept, kui_slot_replay, kui_slot_fill and the KUI_SLOT_* codes
 * (kui_component answers a KUI_FILL_* code), kui_reply (kui_emit is the one
 * way an extension speaks) and the kui_ext_slots export (a plugin that
 * still exports it is refused with the reason). Renamed: kui_slot_name,
 * kui_slot_namespace and kui_slot_params are kui_instance_name,
 * kui_instance_namespace and kui_instance_params. kui_devtools_tab takes
 * the component and its props in place of a slot. KuiEvent.slot is
 * KuiEvent.instance, the same field renamed. No struct moved by the fold.
 * The same ABI then gives the word a new meaning (ADR 0067, the new slot):
 * kui_slot declares a contribution slot every loaded extension may add
 * components to, through the optional kui_ext_contributions export and its
 * KuiContribution rows; kui_instance_slot tells an instance which slot it
 * was placed in; and KuiEvent appends `from`, the namespace of the
 * provider that raised a component event (80 bytes on 64-bit, from 64).
 * And KuiSpec appends focus_ring (816 bytes on 64-bit, from 808), the core
 * focus ring's colour (backlog C93), then min_column, hidden, on_query and
 * when (840 bytes; ADR 0069), then on_typeahead and active_index (856
 * bytes; ADR 0070, kui_answer_typeahead answering the first), then
 * essential_motion (864 bytes; backlog C107), then dx and dy (backlog
 * C105) and opens_on_press (backlog C108), 872 bytes, then on_item_key
 * (880 bytes; backlog C120), then text_color (888 bytes; backlog C130),
 * then float_escape into the tail padding (888 bytes still; ADR 0074,
 * which stops reading float_clip: a parent-anchored float takes its
 * parent's clip unless it escapes); kui_tab_moves_focus (backlog C99),
 * kui_is_group_hovered and kui_is_group_pressed (backlog C92),
 * kui_set_rules_appearance (backlog C113), kui_platform with its
 * KUI_PLATFORM_* codes (backlog C116), kui_focus_item (backlog C125) and
 * kui_scale (backlog C127) are new functions. After alpha.68, still at 39
 * since no struct moved: kui_open_menu_with, a context menu held to a
 * size or kept in the window (backlog F210).
 *
 * ABI 40 appends bg_pad to KuiSpan (its 64-bit size goes from 56 to 64;
 * spans travel as an array, so the stride moved): how far a span's
 * background reaches past its first and last glyphs (backlog F227).
 * Recompile; zeroed, a background is flush with its glyphs, as it was.
 * The same ABI appends atlas_dirty_rect to KuiDrawData (136 bytes on
 * 64-bit, from 120): the part of the atlas to upload (backlog F228). An
 * [out] struct, so a host that reserved the shorter one is written no
 * further than its size and uploads the page whole, as it did.
 * New with it, moving no struct: kui_perf_note (backlog F216), and
 * kui_thread_span_begin and kui_thread_span_end (backlog F215); and
 * kui_set_clipboard_files with KUI_MENU_ACTION_SET_CLIPBOARD_FILES, files
 * for the clipboard, their paths in the action's text (backlog F247); and
 * kui_channel_append (backlog C147), kui_channel_filter_f64,
 * kui_channel_filter_str, kui_channel_sort and kui_channel_take with the
 * KUI_CHANNEL_EQUAL / _CONTAINS / _CONTAINS_ANY_CASE ways (backlog C148),
 * and the opaque KuiChannelLanes with kui_channel_lanes, _free, _count,
 * _extent and _window, and KUI_CHANNEL_RUN (ADR 0075); and
 * kui_open_recording with KUI_MENU_ACTION_OPEN_RECORDING, a recording
 * opened in kui-perf (backlog F253).
 *
 * ABI 41 is a stretch (scaleX / scaleY, backlog C149; the 2026-10-28
 * amendment of docs/adr/0043-a-node-turns-about-its-pivot.md). KuiClip
 * inserts stretch[3] - sx, sy, shear - after transform: twenty-three
 * words where it was twenty, a [lib] array element, so a host that
 * strides KuiDrawData.clips reads the new stride; a renderer that ignores
 * the new words draws a stretched subtree unstretched. KuiKeyframe and
 * KuiEnter append scale_x and scale_y with KUI_KF_SCALE_X / _Y and
 * KUI_ENTER_SCALE_X / _Y - KuiKeyframe an array element, KuiEnter
 * embedded twice in KuiSpec, which moves every field after enter - and
 * KuiSpec appends scale_x and scale_y (912 bytes on 64-bit, from 888).
 * Recompile; zeroed, nothing stretches.
 *
 * ABI 42 is for a host that draws the UI over a world of its own (the
 * Replicator Bloom wishlist, backlog F233-F239). KuiSpec appends host_hit
 * with KUI_HOST_HIT_AUTO / _BLOCK / _PASS (920 bytes on 64-bit, from
 * 912), what kui_hit and kui_pointer_wants count the box as; and
 * kui_hit, kui_pointer_wants and kui_keyboard_wants are new functions.
 * KuiDrawData appends bounds (152 bytes on 64-bit, from 136), where the
 * frame drew. kui_ctx_new_in, a context in another's session, is new
 * (backlog F237). Recompile; zeroed, a box counts as derived, and a caller
 * that reserved the old size is filled to it. Still 42 with
 * KUI_ROLE_PROGRESS and KUI_ROLE_METER, new constants appended to the
 * roles, and kui_progress, a new function (backlog F267): no struct moved.
 *
 * ABI 43 adds KuiSpec.track_layout in the 64-bit tail padding. Recompile
 * and zero-initialize the field to keep the default.
 *
 * ABI 44 appends KuiSpec.keep_keyboard (928 bytes on 64-bit, from 920).
 * Recompile hosts and zero-initialize it for the default.
 *
 * ABI 45 appends checked_set and multiselectable to KuiSpec (936 bytes
 * on 64-bit). Recompile hosts and zero-initialize both for the defaults.
 */
#define KUI_ABI_VERSION 45u
uint32_t kui_abi_version(void);

/* -- Who writes what ------------------------------------------------------
 *
 * [in]     You allocate and fill it; the library reads it. Zero-initialize
 *          and set what you need - a zeroed field is the documented default.
 *          A later kui may append fields, and when it does it bumps
 *          KUI_ABI_VERSION: the library reads the whole struct, so a
 *          shorter one is not fine (the ABI block says why this once
 *          claimed otherwise). Recompile, and the zeroed new field is
 *          its default.
 *          KuiSpec, KuiSizing, KuiKeyframe, KuiEnter, KuiTextStyle, KuiSpan,
 *          KuiCell, KuiMenuItem, KuiMenu, KuiPlay, KuiAudio, KuiWindowConfig,
 *          KuiRunConfig, KuiColorToken, KuiLengthToken, KuiColorOp,
 *          KuiDerivedToken, KuiFamilyToken, KuiFileFilter, KuiFileDialog,
 *          KuiGradientStop, KuiGradient, KuiWindowEvents, KuiContribution.
 *
 * [out]    You allocate it; the library WRITES it. These lead with a
 *          `uint32_t size` you set to sizeof the struct, and the library
 *          writes no further than that - which is what lets a later kui
 *          append a field without writing past the end of what your build
 *          reserved. Start from the KUI_*_INIT initializer:
 *
 *              KuiEvent ev = KUI_EVENT_INIT;
 *              while (kui_poll_event(ctx, &ev)) { ... }
 *
 *          A call whose `size` is below the ABI-1 layout (which is what a
 *          zeroed or never-set one looks like) writes nothing and returns
 *          false, rather than guessing; it also consumes nothing, so a
 *          refused kui_poll_event leaves the event queued (the payload from
 *          the previous poll is released either way). On return
 *          `size` holds how many bytes were filled, which is stable across
 *          a loop that reuses one struct.
 *          KuiEvent, KuiDrawData, KuiTextMetrics, KuiScrollGeometry,
 *          KuiWindowCommand, KuiMenuAction, KuiTextHit, KuiCaretRect,
 *          KuiLayoutRect, KuiTheme, KuiMetrics.
 *
 * [out[]]  You allocate an ARRAY; the library fills up to `cap` elements.
 *          A `size` field cannot help here: the library strides by its own
 *          sizeof, so element 1 lands past your element 1 no matter what
 *          element 0 says, and the write happens before any in-band
 *          handshake could be read. If one of these ever has to grow, it
 *          grows by gaining an explicit stride argument - a source break
 *          every host sees - and by bumping KUI_ABI_VERSION. Until then the
 *          version check is the whole guard.
 *          KuiAccessNode, KuiAccessRun, KuiWarning, KuiAudioCommand,
 *          KuiAnnouncement, KuiSystemFont.
 *
 * [lib]    The library allocates it; you read it. KuiQuad, KuiClip,
 *          KuiFragmentDraw and KuiTextureDraw, through KuiDrawData.quads /
 *          .clips / .fragments / .textures. The same stride problem mirrored - you walk the
 *          array with your sizeof - except read-only, so a mismatch
 *          misreads every element after the first rather than corrupting
 *          anything. Guarded by KUI_ABI_VERSION.
 *
 * KuiStr is the exception and is frozen: it crosses both ways (kui_edit_text
 * and kui_value_as_str write one) and will never be more than (ptr, len).
 * KuiEvent also reaches kui_run's callback as a library-owned
 * `const KuiEvent *`; one struct behind a pointer is safe to append to, so
 * it is the [out] use above that pins the type.
 */

typedef struct KuiCtx KuiCtx;
typedef struct KuiValue KuiValue;
/* Where an extension's answer goes, carried on the event its
 * kui_ext_on_event is handed and passed straight back to kui_emit. Opaque
 * on purpose: it is a function pointer into the copy of the library that
 * opened it, which is how an answer reaches the host even when the plugin
 * was linked against a different copy - the case Windows forces, since a
 * DLL may not leave kui_emit undefined and take it from the executable the
 * way ELF does. Never allocate, dereference or store one. */
typedef struct KuiReplySink KuiReplySink;

typedef struct KuiStr {
    const uint8_t *ptr;
    size_t len;
} KuiStr;

#define KUI_STR(s) ((KuiStr){(const uint8_t *)(s), strlen(s)})

/* Whether a borrowed string is `lit`. Every string this API hands back is a
 * (ptr, len) pair into memory the library owns, NUL-terminated by nothing,
 * so `strcmp` is wrong on it and every C host writes this on its first day
 * - reading an event's `kind`, an instance's name. Here once instead. */
static inline bool kui_str_eq(KuiStr s, const char *lit) {
    size_t n = strlen(lit);
    return s.len == n && memcmp(s.ptr, lit, n) == 0;
}

/* Sizing tags */
enum { KUI_FIT = 0, KUI_GROW = 1, KUI_FIXED = 2, KUI_PERCENT = 3, KUI_CALC = 4 };
/* KuiSpec.min_w / min_h: the node's own fit size as its floor (`minWidth:
 * "fit"` elsewhere) - a grow child that never goes below its content. Any
 * negative min but KUI_MIN_NONE means this; the name is the one to write.
 * 0 is undeclared: no floor, except for a child giving in an overflowing
 * row that holds a share of the room (a KUI_PERCENT or KUI_CALC size),
 * which stops at its content as a CSS flex item does (`min-width: auto`).
 * KUI_MIN_NONE declares 0 - no floor even there, CSS's `min-width: 0`. */
#define KUI_MIN_FIT (-1.0f)
#define KUI_MIN_NONE (-2.0f)
/* Directions. KUI_TABLE is a column whose rows' children line up in
 * columns: the nth in-flow child of every row is a cell of
 * column n, and a column is as wide as its widest cell, so a label column
 * sits at its longest label with no width picked by hand. A cell's width
 * sizes its column (KUI_FIT and KUI_FIXED are content, KUI_GROW grows the
 * column, KUI_PERCENT takes its cut of the row), its min_w / max_w clamp
 * it, and a bare kui_text in a row is a cell held to its column. The rows
 * are rows - give them {KUI_GROW, 1} for the columns to grow into - with
 * their own gap, padding, bg, hover and click; a row of a table never
 * wraps. Everything else is the column's: gap is between rows, scroll y
 * scrolls them. */
enum { KUI_COLUMN = 0, KUI_ROW = 1, KUI_TABLE = 2 };
/* Alignment (KuiSpec.main_align / cross_align, a float's attach points).
 * The first three are every axis's. The spreads deal the main axis's free
 * space out: BETWEEN between the children (none at the ends), AROUND an
 * equal share per child split to its two sides, EVENLY equal gaps and
 * ends - on main_align only. BASELINE lines up the first baselines of a
 * row's children's text (a child with none by its bottom edge) - on a
 * row's cross_align only. Anywhere else they lay out as KUI_START (AROUND
 * and EVENLY as KUI_CENTER) and warn "align-ignored". */
enum {
    KUI_START = 0,
    KUI_CENTER = 1,
    KUI_END = 2,
    KUI_SPACE_BETWEEN = 3,
    KUI_SPACE_AROUND = 4,
    KUI_SPACE_EVENLY = 5,
    KUI_BASELINE = 6,
};
/* Quad kinds */
/* KUI_QUAD_GLYPH_SUBPIXEL: atlas rgb are per-channel coverages (needs
 * per-channel / dual-source blending; else use the atlas alpha as a mask).
 * Only produced after kui_set_subpixel_text(ctx, true). */
/* KUI_QUAD_SHADOW: `color` fills a rounded rect inset from the quad by
   `blur` on every side, its edge ramped over `blur` px, except under the
   node's own box, carried in the fields a shadow has no other use for:
   `uv` its insets from the quad as float bits (left, top, right, bottom,
   physical px; memcpy each uint32_t into a float, as a segment's ends),
   and its radii tl, tr, br in border_color's r, g, b and bl in border_w
   (border_color's alpha is 0). Multiply the shadow by one less the box's
   own coverage there; a renderer that ignores them draws the shadow whole
   under the node. */
/* KUI_QUAD_SEGMENT: a round-capped stroke between two endpoints. `uv` holds
 * them as float bits - x0, y0, x1, y1 in physical px, memcpy each uint32_t
 * into a float - `border_w` is the stroke width and `color` the stroke; the
 * quad is the bounding box padded past the edge ramp. A renderer evaluates
 * the capsule SDF against the fragment position. Ignores radius,
 * border_color and blur. */
/* KUI_QUAD_FRAGMENT: a box a registered WGSL function paints. `uv[0]` is an
 * index into KuiDrawData.fragments, which carries the handle and the
 * sixteen parameters; the other three words are zero. rect, radius, clip
 * and clip_radius are the node's and mean what they always do. `color.a`
 * is the group opacity and the rest of `color` is unused, because the
 * fragment returns its own colour; border_color, border_w and blur are
 * zero. Get the WGSL with kui_fragment_source, which wraps the app's
 * function in the prelude and epilogue the core validated it against. */
/* KUI_QUAD_TEXTURE: a registered image drawn from a texture of its own
 * rather than the atlas - one that did not fit a page, or whose pixels
 * kui_image_update replaced. `uv[0]` is an index into
 * KuiDrawData.textures, which carries the handle, the pixels' size and
 * revision, and the texel rect to show IN THAT TEXTURE; the other three
 * words are zero. Everything else is what a KUI_QUAD_IMAGE's is: get the
 * bytes with kui_image_pixels, upload them when `rev` moved, bind that
 * texture in the atlas's place and draw it as an image. On both image
 * kinds `border_w` is the `sampling` flag: 0 linear, 1 nearest. */
/* KUI_QUAD_BACKDROP: blur what is already drawn under `rect` - a node's
 * backdrop_blur. `blur` is the radius (a Gaussian's standard deviation)
 * in physical px; radius, clip and the clip's radii shape the region as
 * they shape a solid; `color.a` is the group opacity, how much of the
 * blurred picture replaces the sharp one, and the rest of `color` is zero.
 * It paints nothing of its own: a renderer reads back the pixels drawn so
 * far under the rect, plus a margin of three `blur` so the edge pulls in
 * what lies outside it, blurs them and writes them back inside the
 * shape. Emitted just before the node's own quads, so what the node
 * paints lies over the blur. A renderer that cannot read its target
 * draws nothing for it. ABI 26. */
/* KUI_QUAD_GROUP_BEGIN / KUI_QUAD_GROUP_END: a faded subtree drawn as one
 * picture (ADR 0056), only after kui_set_opacity_groups(ctx, true). The
 * quads between the two are drawn into a picture of their own, over
 * nothing, with none of the group's fade; the end marker then draws that
 * picture into whatever holds it - the frame, or the group around it -
 * at `color.a`, the group's fade. Both carry the group's bounds in
 * `rect` (whole physical px inside the viewport) and its fade in
 * `color.a`; `uv[0]` is the other marker's index. The end's clip is the
 * entry that clips nothing: what the group drew was clipped as it was
 * drawn. Groups nest. A renderer drawing them draws glyphs inside a group
 * as alpha masks. ABI 37. */
/* KUI_QUAD_SPRITES reserves a marker for Rust and Lua canvas buffers.
 * Hosts without the sprite draw list should skip it. */
enum { KUI_QUAD_SOLID = 0, KUI_QUAD_GLYPH_MASK = 1, KUI_QUAD_GLYPH_COLOR = 2,
       KUI_QUAD_IMAGE = 3, KUI_QUAD_GLYPH_SUBPIXEL = 4, KUI_QUAD_SHADOW = 5,
       KUI_QUAD_SEGMENT = 6, KUI_QUAD_FRAGMENT = 7, KUI_QUAD_TEXTURE = 8,
       KUI_QUAD_BACKDROP = 9, KUI_QUAD_GROUP_BEGIN = 10, KUI_QUAD_GROUP_END = 11,
       KUI_QUAD_SPRITES = 12 };
/* How an image's texels are read between pixels (kui_image_with) */
enum { KUI_SAMPLING_LINEAR = 0, KUI_SAMPLING_NEAREST = 1 };
/* How an image's pixels meet its box (kui_image_with): stretched, the
 * largest rect of its aspect that fits (centred), or the box filled and
 * the rest cropped (centred). The box itself is the same in every mode. */
enum { KUI_FIT_FILL = 0, KUI_FIT_CONTAIN = 1, KUI_FIT_COVER = 2 };
/* How an svg draws (kui_svg): kui paths when every shape is one a path
 * draws exactly and an image when it is not, always paths, always an image */
enum { KUI_SVG_AUTO = 0, KUI_SVG_PATHS = 1, KUI_SVG_IMAGE = 2 };
/* How an svg's viewBox sits in its box (kui_svg): whole and centred,
 * filling it with the overflow clipped, or stretched */
enum { KUI_SVG_CONTAIN = 0, KUI_SVG_COVER = 1, KUI_SVG_FILL = 2 };
/* Font families (KuiTextStyle.family) */
enum { KUI_FONT_SANS = 0, KUI_FONT_SERIF = 1, KUI_FONT_MONO = 2 };
/* Line breaking (KuiTextStyle.wrap) */
enum { KUI_WRAP_WORD = 0, KUI_WRAP_GLYPH = 1, KUI_WRAP_NONE = 2, KUI_WRAP_BREAK_SPACES = 3 };
/* Span flags */
enum {
    KUI_SPAN_BOLD = 1u << 0,
    KUI_SPAN_ITALIC = 1u << 1,
    KUI_SPAN_UNDERLINE = 1u << 2,     /* a line under the span, where the face puts it */
    KUI_SPAN_STRIKETHROUGH = 1u << 3, /* a line through it */
    KUI_SPAN_FAMILY = 1u << 4,        /* KuiSpan.family names the span's face (ABI 26) */
};
/* KuiTextStyle.decoration: the same two lines over a whole text. */
enum { KUI_DECO_UNDERLINE = 1u << 0, KUI_DECO_STRIKETHROUGH = 1u << 1 };
/* An underline's shape (KuiTextStyle.underline_style, KuiSpan.underline_style):
 * the face's line, a wave three strokes tall with a six-stroke period, dots
 * two strokes across and four apart. A non-solid style implies the underline. */
enum { KUI_UNDERLINE_SOLID = 0, KUI_UNDERLINE_WAVY = 1, KUI_UNDERLINE_DOTTED = 2 };
/* Overflow flags */
enum { KUI_CLIP = 1u << 0, KUI_SCROLL_X = 1u << 1, KUI_SCROLL_Y = 1u << 2 };
/* Editing keys (kui_input_key) */
enum {
    KUI_KEY_LEFT = 0, KUI_KEY_RIGHT, KUI_KEY_UP, KUI_KEY_DOWN,
    KUI_KEY_HOME, KUI_KEY_END, KUI_KEY_PAGE_UP, KUI_KEY_PAGE_DOWN,
    KUI_KEY_BACKSPACE, KUI_KEY_DELETE, KUI_KEY_ENTER, KUI_KEY_TAB,
    KUI_KEY_SELECT_ALL, KUI_KEY_ESCAPE, KUI_KEY_UNDO, KUI_KEY_REDO,
};
/* Modifier bits (kui_input_key) */
/* KUI_MOD_CTRL is Control itself: off a Mac set with KUI_MOD_DOC, on one
 * the key Command is not (backlog C94). */
enum { KUI_MOD_SHIFT = 1u << 0, KUI_MOD_WORD = 1u << 1, KUI_MOD_DOC = 1u << 2, KUI_MOD_CTRL = 1u << 3 };
/* Physical modifier bits (kui_input_modifiers) */
enum {
    KUI_KMOD_SHIFT = 1u << 0,
    KUI_KMOD_CTRL = 1u << 1,
    KUI_KMOD_ALT = 1u << 2,
    KUI_KMOD_SUPER = 1u << 3,
};
/* Beside them in kui_input_key_down's kmods: the lock state
 * at the press, and which of a key's twins it was - the left or right
 * modifier, the keypad's digit or the main block's. Zero is no lock and the
 * standard key. KUI_KLAYOUT_NONLATIN says the layout the press was typed
 * on writes no Latin: every key's `code` is then the
 * US-QWERTY key at `physical`, the layout's ASCII too; zero judges each
 * key by itself, as before. */
enum {
    KUI_KLOCK_CAPS = 1u << 4,
    KUI_KLOCK_NUM = 1u << 5,
    KUI_KLAYOUT_NONLATIN = 1u << 6,
    KUI_KLOC_LEFT = 1u << 8,
    KUI_KLOC_RIGHT = 2u << 8,
    KUI_KLOC_NUMPAD = 3u << 8,
};
/* Text edit flags (kui_text_edit). AUTOFOCUS asks once: the editor takes
 * focus on the frame the flag starts being declared, and only while
 * nothing holds focus. WRAP
 * is the wrap row declared on a single-line field: it folds to its width
 * by KuiTextStyle.wrap the way a document does, and keeps a field's
 * keyboard - Enter submits, no newline is admitted, the caret opens at
 * the end. A MULTILINE editor wraps either way. KEEP_TAB makes an editor's
 * Tab the app's: the press goes to the on_key sink above it instead of
 * walking the focus ring. A MULTILINE editor takes Tab as indentation
 * (Shift-Tab takes it back) and is left by Escape then Tab, by the
 * window's "Tab moves focus" toggle (Ctrl+M, Ctrl+Shift+M on macOS;
 * kui_tab_moves_focus reads it), or by Tab under Ctrl, Alt or the
 * platform primary; one that declares TAB_MOVES_FOCUS is left by Tab and
 * Shift-Tab as a field is, as a browser's textarea is.
 * SECURE is a password field: drawn as a bullet per grapheme, no copy or
 * cut, no composition, no undo history, read as KUI_ROLE_PASSWORD_INPUT
 * with the bullets as its value, and kui_secure_input_get and
 * kui_ime_off_get answer true while it has focus. kui_edit_text still
 * reads the text. A frame that does not declare it forgets it, its text
 * zeroed (an ordinary editor's draft is kept while hidden), so a form
 * opened again starts empty; the text the app was handed, by an
 * on_change or kui_edit_text, is the app's to clear. Declared without
 * SECURE on a later frame, the same
 * editor shows its text again (a "show password" toggle); MULTILINE is
 * ignored with it. */
enum {
    KUI_EDIT_MULTILINE = 1u << 0,
    KUI_EDIT_AUTOFOCUS = 1u << 1,
    KUI_EDIT_WRAP = 1u << 2,
    KUI_EDIT_KEEP_TAB = 1u << 3,
    KUI_EDIT_SECURE = 1u << 4,
    /* `initial` is the editor's value, not its seed (ADR 0047): on every
     * frame it differs from the editor's text the editor is brought to
     * it, as a splice - a caret before the change stays, one after it
     * moves with the text - joining the undo step of the edit it answers.
     * Declare on_change with it, or the field reverts every keystroke
     * (edit-value-without-handler). ABI 33. */
    KUI_EDIT_VALUE = 1u << 5,
    KUI_EDIT_TAB_MOVES_FOCUS = 1u << 6,
    KUI_EDIT_SPELLCHECK = 1u << 7
};
/* Float modes (KuiSpec.float_mode). For the named presets the other
 * bindings take ("below", "above", ...), see kui_spec_float_preset. */
enum { KUI_FLOAT_NONE = 0, KUI_FLOAT_PARENT = 1, KUI_FLOAT_VIEWPORT = 2 };
/* Window-chrome roles (KuiSpec.window_role). Chrome nodes turn input into
 * window commands (kui_take_window_command), never events. */
enum {
    KUI_WINDOW_NONE = 0,
    KUI_WINDOW_DRAG = 1,
    KUI_WINDOW_CLOSE = 2,
    KUI_WINDOW_MINIMIZE = 3,
    KUI_WINDOW_MAXIMIZE = 4,
};
/* Easing curves (KuiSpec.easing). */
enum {
    KUI_EASE_OUT = 0,
    KUI_EASE_LINEAR = 1,
    KUI_EASE_IN = 2,
    KUI_EASE_IN_OUT = 3,
    /* The springs integrate with momentum: transition_ms is about how long
     * one takes to get there, and each has a bounce of its own, which
     * KuiSpec.bounce replaces. */
    KUI_EASE_SPRING = 4, /* bounce 0.25: a hint of overshoot */
    KUI_EASE_BOUNCY = 5, /* bounce 0.5 */
    KUI_EASE_SMOOTH = 6, /* bounce 0: glides in, no overshoot */
    KUI_EASE_SNAPPY = 7, /* bounce 0.15 */
};
/* Window commands (KuiWindowCommand.kind, kui_take_window_command). The
 * first four are what chrome nodes ask for, about the window they were
 * drawn in; KUI_CMD_OPEN and KUI_CMD_CLOSE are also what the declared
 * window set's diff decides (kui_window_declare). The last two are what
 * the app itself asked for (kui_set_window_size / kui_focus_window). */
enum {
    KUI_CMD_START_DRAG = 1,
    KUI_CMD_CLOSE = 2,
    KUI_CMD_MINIMIZE = 3,
    KUI_CMD_TOGGLE_MAXIMIZE = 4,
    KUI_CMD_OPEN = 5,
    KUI_CMD_SET_SIZE = 6,
    KUI_CMD_FOCUS = 7,
    /* Draw cmd.window again: another window's input changed what it shows
     * (the devtools window hovering a node the main window outlines). A host
     * that redraws every window on every event may ignore it. */
    KUI_CMD_REDRAW = 8,
    KUI_CMD_SET_FULLSCREEN = 9, /* width: enabled 0/1; height: display+1, 0=current */
    KUI_CMD_SET_VISIBLE = 10, /* width: visible 0/1 */
    KUI_CMD_SET_CLOSE_HIDES = 11, /* width: enabled 0/1 */
};

/* [in] */
typedef struct KuiSizing {
    uint32_t tag;
    float value;
} KuiSizing;

/* How keyframes cycle (KuiSpec.repeat): CSS animation-direction. */
enum {
    KUI_REPEAT_NORMAL = 0,
    KUI_REPEAT_REVERSE = 1,
    KUI_REPEAT_ALTERNATE = 2,
    KUI_REPEAT_ALTERNATE_REVERSE = 3,
};
/* Which KuiKeyframe fields are set (KuiKeyframe.set bits). */
enum {
    KUI_KF_AT = 1u << 0,
    KUI_KF_WIDTH = 1u << 1,
    KUI_KF_HEIGHT = 1u << 2,
    KUI_KF_BG = 1u << 3,
    KUI_KF_RADIUS = 1u << 4,
    KUI_KF_OPACITY = 1u << 5,
    KUI_KF_ROTATE = 1u << 6, /* ABI 27 */
    KUI_KF_SCALE = 1u << 7,  /* ABI 27 */
    KUI_KF_OFFSET = 1u << 8, /* dx and dy, together; ABI 27 */
    KUI_KF_SCALE_X = 1u << 9, /* ABI 41 */
    KUI_KF_SCALE_Y = 1u << 10, /* ABI 41 */
};

/* One CSS-style keyframe stop. A zeroed stop sets nothing: `set` says which
 * fields count, so 0 stays a legal value for each. Stops without KUI_KF_AT
 * spread evenly (a lone stop sits at 1 and animates from the node's own
 * value); declared `at`s must not decrease. Sizings animate their amount
 * only, in the form the spec's own width/height declares. */
/* [in] */
typedef struct KuiKeyframe {
    uint32_t set;
    float at; /* 0..1 */
    KuiSizing width, height;
    uint32_t bg; /* 0xRRGGBBAA */
    float radius;
    float opacity; /* group opacity 0..1 */
    float rotate;  /* turns clockwise (KUI_KF_ROTATE), ADR 0043; ABI 27 */
    float scale;   /* a uniform scale about the pivot (KUI_KF_SCALE); ABI 27 */
    /* Logical px from where layout put the node (KUI_KF_OFFSET, both
     * together): the node and its subtree are drawn and hit that far away
     * at this stop - a bob, a drift, a shake. ABI 27 (backlog F132). */
    float dx, dy;
    /* A stretch across (KUI_KF_SCALE_X) and down (KUI_KF_SCALE_Y) about
     * the pivot, multiplying scale. ABI 41 (backlog C149). */
    float scale_x, scale_y;
} KuiKeyframe;

/* A box's gradient (KuiSpec.gradient,
 * docs/adr/0042-a-gradient-is-an-image-the-core-paints.md), painted over
 * bg and under the border and the children. KUI_GRADIENT_LINEAR runs along
 * angle - turns clockwise from east, so 0 is to the right and 0.25 down -
 * and KUI_GRADIENT_RADIAL out from (at_x, at_y), fractions of the box, to
 * its farthest corner. Both are defined on the box's unit square and
 * stretched to it: an eighth of a turn runs corner to corner at any
 * aspect. A stop's at is 0..1, or negative for a stop spaced evenly
 * between its neighbours that have one; two stops or more, mixed in
 * straight sRGB with the alpha premultiplied. The core rasterizes each
 * distinct gradient once into the atlas and the box draws it as one
 * KUI_QUAD_IMAGE, so a renderer that draws an image draws a gradient. It
 * does not tween. The struct and its stops are read during the call.
 * A zeroed struct is not the default the other bindings have: a stop's
 * at of 0 is the start and not "spaced evenly" - write -1 for that - and
 * a radial one's (0, 0) is the top left corner, (0.5, 0.5) the middle. */
enum { KUI_GRADIENT_LINEAR = 0, KUI_GRADIENT_RADIAL = 1 };
/* [in] */
typedef struct KuiGradientStop {
    uint32_t color; /* 0xRRGGBBAA */
    float at;       /* 0..1; < 0: spaced between its neighbours */
} KuiGradientStop;
/* [in] */
typedef struct KuiGradient {
    uint32_t kind; /* KUI_GRADIENT_* */
    float angle;
    float at_x, at_y;
    const KuiGradientStop *stops;
    size_t stops_len;
} KuiGradient;

/* Which KuiEnter fields are set (KuiEnter.set bits); 0 = no entrance. */
enum {
    KUI_ENTER_OFFSET = 1u << 0,
    KUI_ENTER_WIDTH = 1u << 1,
    KUI_ENTER_HEIGHT = 1u << 2,
    KUI_ENTER_BG = 1u << 3,
    KUI_ENTER_RADIUS = 1u << 4,
    KUI_ENTER_OPACITY = 1u << 5,
    KUI_ENTER_ROTATE = 1u << 6, /* ABI 27 */
    KUI_ENTER_SCALE = 1u << 7,  /* ABI 27 */
    /* On an exit only, a flag with no field: the node keeps its room in the
     * layout until its exit ends, so what follows moves in after it has
     * gone (backlog C110). ABI 39. */
    KUI_ENTER_KEEP_ROOM = 1u << 8,
    KUI_ENTER_SCALE_X = 1u << 9, /* ABI 41 */
    KUI_ENTER_SCALE_Y = 1u << 10, /* ABI 41 */
};

/* Where a node starts the first frame it is seen (KuiSpec.enter): the slots
 * `set` names ease in from these values over transition_ms instead of
 * snapping — dx/dy slide it in from that far away (logical px), bg fades
 * the node and opacity the whole subtree in. A node drawn again after a
 * frame away enters again. Zeroed = none. */
/* [in] */
typedef struct KuiEnter {
    uint32_t set;
    float dx, dy;
    KuiSizing width, height;
    uint32_t bg; /* 0xRRGGBBAA */
    float radius;
    float opacity; /* group opacity 0..1; 0 fades the subtree in */
    float rotate;  /* turns clockwise (KUI_ENTER_ROTATE), ADR 0043; ABI 27 */
    float scale;   /* a uniform scale (KUI_ENTER_SCALE): 0 grows the
                      subtree in from nothing; ABI 27 */
    /* A stretch across (KUI_ENTER_SCALE_X) and down (KUI_ENTER_SCALE_Y)
     * about the pivot: a chart's lines entering where the old range drew
     * them, settling to 1. ABI 41 (backlog C149). */
    float scale_x, scale_y;
} KuiEnter;

/* [in] Zero-initialized KuiSpec is a fit-sized transparent column. Colors
 * are 0xRRGGBBAA with 0 meaning "none". Fields mirror the shared prop schema
 * (crates/kui-core/src/schema.rs) and are append-only, which is safe here
 * precisely because the library only reads this one: see "Who writes what".
 * `tooltip` was appended that way, and did not bump KUI_ABI_VERSION. */
typedef struct KuiSpec {
    KuiSizing width, height;
    float min_w, max_w, min_h, max_h; /* clamps; max 0 = unconstrained,
                                         min KUI_MIN_FIT = the fit size,
                                         KUI_MIN_NONE = a declared 0 */
    uint32_t dir; /* KUI_COLUMN / KUI_ROW / KUI_TABLE */
    float pad_l, pad_r, pad_t, pad_b;
    float gap;
    uint32_t main_align, cross_align;
    uint32_t bg; /* (pixel_snap, on whole pixels, is appended at the end: ABI 20.) */
    uint32_t border_color;
    float border_w;
    float radius;
    uint32_t overflow; /* KUI_CLIP | KUI_SCROLL_X | KUI_SCROLL_Y */
    /* Out-of-flow positioning: 0 = in flow, KUI_FLOAT_PARENT/VIEWPORT anchors.
     * Attach points use KUI_START/CENTER/END; dx/dy is a logical-px offset.
     * kui_spec_float_preset fills all of these from a preset name. */
    uint32_t float_mode;
    uint32_t float_anchor_x, float_anchor_y;
    uint32_t float_self_x, float_self_y;
    float float_dx, float_dy;
    uint32_t float_fit; /* non-zero: flip across the anchor / clamp to stay in the viewport */
    /* (float_clip, the parent's clip on a float, is appended at the end:
     * ABI 19.) */
    uint32_t hoverable; /* non-zero: hover-track without a click payload (kui_is_hovered) */
    uint32_t window_role; /* KUI_WINDOW_*; makes this node window chrome */
    /* > 0: ease sizing/color/radius changes over this many ms (needs a stable
     * key via kui_open_keyed, and kui_set_time each frame). */
    float transition_ms;
    uint32_t easing; /* KUI_EASE_* */
    uint32_t slide;  /* non-zero: also ease the position (siblings slide) */
    /* Declarative pointer styling, resolved by the core when the node opens
     * (no kui_is_hovered round trip; eases with transition_ms). 0 = none.
     * Any of these makes the node hover-tracked. */
    uint32_t hover_bg;   /* 0xRRGGBBAA while hovered (or its hover group is) */
    uint32_t pressed_bg; /* 0xRRGGBBAA while pressed */
    /* Hover group name (empty = none): members show hover_bg / pressed_bg
     * together (a split button, a multi-piece shape). Hashed, not retained. */
    KuiStr hover_group;
    /* Per-corner radii: with per_corner non-zero, radius_tl..radius_bl are
     * the four corner radii (clockwise from the top-left) and `radius` is
     * ignored; zero keeps the uniform `radius` on every corner. */
    uint32_t per_corner;
    float radius_tl, radius_tr, radius_br, radius_bl;
    /* CSS-style keyframes: the slots the stops name (width, height, bg,
     * radius) cycle through them over transition_ms — forever, without the
     * view redrawing, sampled off kui_set_time's clock — in the `repeat`
     * direction (KUI_REPEAT_*), held back by delay_ms so siblings given
     * different delays run out of phase. Slots no stop names still ease
     * toward what the spec declares. The array is read while the node
     * opens and not retained; NULL / 0 = none. */
    uint32_t repeat;
    float delay_ms;
    const KuiKeyframe *keyframes;
    size_t keyframes_len;
    /* Entrance transition (see KuiEnter); `set` = 0 leaves first sight
     * snapping as before. Needs transition_ms (defaults to 200 if 0) and a
     * stable key; with `slide` the position keeps easing afterwards, without
     * it only the entrance moves. */
    KuiEnter enter;
    /* Registered sounds (kui_sound_add) played when the node is clicked /
     * the pointer enters it; 0 = none. Either makes the node hover-tracked. */
    uint64_t click_sound;
    uint64_t hover_sound;
    /* Layout message (NULL = none): the rect layout gave the node arrives
     * as this message with layout:{x, y, w, h, parent:{x,y,w,h}, scale} in
     * it (logical px, viewport coords) on its first frame and whenever it
     * changes — never on a frame that left it alone. Borrowed: cloned while
     * the node opens, so you keep ownership; kui_value_null() asks for the
     * event with no message of yours, as {layout:{...}} alone.
     * Needs a stable key (kui_open_keyed). */
    const KuiValue *on_layout;
    /* Accessibility. role: KUI_ROLE_*
     * (0 = unset: the core derives one — an on_click node is a button, an
     * editor a text input, a scrolling box a scroll view, a plain box
     * nothing; KUI_ROLE_NONE hides the node and its subtree). label: the
     * accessible name (empty = none; a button, link, tab or heading is then
     * named by the text inside it, an image or icon button has no name and
     * the core warns). checked: a checkbox / radio / switch role's on
     * state (see checked_set below for list items and cells). value_*:
     * a slider, progress or meter role's position and range, each present
     * when its KUI_VALUE_* bit is in value_set. */
    uint32_t role;
    KuiStr label;
    uint32_t checked;
    uint32_t value_set;
    float value_now, value_min, value_max;
    /* On a KUI_ROLE_LINE of a custom editor (an on_key sink with a
     * KUI_ROLE_TEXT_INPUT / MULTILINE_TEXT_INPUT role that draws its own
     * text): the caret's byte offset into the line's text, and the byte
     * offset of the selection's other end; present when KUI_VALUE_CARET /
     * KUI_VALUE_ANCHOR are in value_set. KUI_VALUE_CARET_SOLID beside
     * KUI_VALUE_CARET says the caret is solid — a block caret in a modal
     * editor's normal mode — so kui_has_caret leaves it out and no blink
     * clock is armed on it, while it still anchors the IME and reads to
     * assistive technology. */
    uint32_t caret;
    uint32_t selection_anchor;
    /* Keyboard focus. focusable:
     * non-zero puts the node in the Tab ring (and a click focuses it)
     * without a click payload or a control role; editors, on_key sinks,
     * on_click nodes and the control roles are focusable already.
     * disabled: non-zero makes the node inert — no click, drag or key sink,
     * no hover / pressed / focus background, skipped by Tab, reported to
     * assistive technology (hover tracking stays so a tooltip can say why).
     * focus_bg: 0xRRGGBBAA while the node holds keyboard-visible focus (Tab
     * or assistive technology put it there); 0 = the core's default ring. */
    uint32_t focusable;
    uint32_t disabled;
    uint32_t focus_bg;
    /* Hover hint (empty = none), the `tooltip` prop of the other bindings:
     * makes the node hover-tracked, becomes its accessible description,
     * and floats the hint below it while the pointer is over it or over
     * anything inside it, the innermost tooltip winning (backlog F179). For a
     * node opened with the kui_open* family or a kui_fragment* door
     * (backlog RG124) kui_close draws that float; a
     * leaf - kui_image, kui_polygon, kui_path, kui_polyline, kui_cells,
     * kui_text_edit - holds no children, and its door floats the hint
     * beside it, anchored to it, below its box (backlog RG113). On a leaf
     * the drawn hint is its description, so a leaf that sets `description`
     * too draws that. For a hint that always draws, or one around custom
     * content, call kui_tooltip / kui_tooltip_with yourself. Borrowed
     * while the node opens. */
    KuiStr tooltip;
    /* Modal surface, NULL = none: while
     * this node is declared the Tab ring is its subtree, everything
     * outside it is inert to the pointer, the wheel and assistive
     * technology (window chrome stays live), and Escape or a press
     * outside emits this message with dismiss:{reason:"escape"|"outside"}
     * in it on the node ("accelerator" for a role menu float an
     * accelerator closed, backlog C109) — the core closes nothing, the app
     * stops opening the node. The last one declared in tree order is the
     * one in effect (a confirm inside a dialog); a modal that must cover
     * the app is a float. Borrowed: cloned while the node opens, so you keep ownership;
     * kui_value_null() asks for the behaviour with no message of yours. */
    const KuiValue *modal;
    /* Context menu, NULL = none: a secondary-button press over this node
     * emits this message with contextmenu:{x, y} in it, the logical point
     * to open the menu at. The press does nothing else — it moves no focus,
     * places no caret and produces no click, so right-clicking a selection
     * keeps it. Routed like a click: the topmost node under the pointer is
     * the one asked. Borrowed: cloned while the node opens, so you keep
     * ownership; kui_value_null() asks for the behaviour with no message
     * of yours. */
    const KuiValue *on_context_menu;
    /* KUI_CURSOR_* (0 = unset). The pointer shape while the pointer is
     * over this node. Unset, the pointer is the I-beam over an editor or
     * a selection scope and the arrow over everything else — an on_click,
     * focusable or on_drag node included, as a native button is — so a
     * hand (KUI_CURSOR_POINTER) over a control, a KUI_CURSOR_GRAB over a
     * handle (KUI_CURSOR_GRABBING while its drag runs, declared by the
     * view as its drag state changes), a splitter's KUI_CURSOR_EW_RESIZE
     * and a disabled control's KUI_CURSOR_NOT_ALLOWED are all declared.
     * kui_button / kui_button_with declare the hand themselves. A node
     * with nothing but a cursor is hover-tracked so it can be found. */
    uint32_t cursor;
    /* Selection and disclosure. selected: non-zero when this node is the
     * current one of its set - the shown tab, the picked row, the link for
     * the page you are on. A KUI_ROLE_TAB reports the state either way (its
     * siblings read as "not selected"); a row or a link reports it only
     * where this is set, since an ordinary list or navigation bar is not a
     * selection. expanded: KUI_EXPANDED_* for a node that shows and hides
     * something (0 = unset: it does not expand, and a reader says nothing
     * about it). "3 of 7" is not declared - the core numbers a
     * KUI_ROLE_LIST's rows and a KUI_ROLE_TAB_LIST's tabs itself, and
     * reports them in KuiAccessNode.pos_in_set / set_size. */
    uint32_t selected;
    uint32_t expanded;
    /* Group opacity: with opacity_set non-zero, `opacity` (0..1) fades this
     * node and its whole subtree. The bit exists so 0 stays expressible —
     * without it, a zeroed struct could not tell "opaque" from "invisible".
     * Under kui_run, or after kui_set_opacity_groups, the subtree is drawn
     * as one picture and faded once (ADR 0056), so a label on its own fill
     * and overlapping pieces fade as one; otherwise every quad carries the
     * fade, and overlapping pieces show their seams through it.
     * Layout, hit-testing and the access tree are untouched: an invisible
     * subtree still takes clicks, exactly like CSS opacity: 0. Eases with
     * transition_ms, and enter.opacity fades a panel in. */
    uint32_t opacity_set;
    float opacity;
    /* Drop shadow: the node's rounded rect, moved by shadow_x/shadow_y,
     * grown by shadow_spread and blurred over shadow_blur, painted in
     * shadow_color behind the node (CSS box-shadow without the inset and
     * multi-shadow forms). 0xRRGGBBAA with 0 = no shadow: nothing else here
     * draws without a color, and a color on its own is a hard shadow
     * exactly behind the node. Outer shadows only; the node's own box is
     * knocked out of it, so a translucent or faded node shows what is
     * under it, not its shadow.
     * All four numbers are logical px and ease with transition_ms. */
    uint32_t shadow_color;
    float shadow_blur;
    float shadow_x, shadow_y;
    float shadow_spread;
    /* Non-zero: children that do not fit the main-axis content box start a
     * new line instead of overflowing it (or shrinking to fit) — a tag
     * list, a chip toolbar, a button row that reflows when the window
     * narrows. cross_gap is the space between the lines; gap stays the
     * space between children along one. Rows only: a column, or a row with
     * KUI_OVERFLOW_SCROLL_X, lays out as if this were 0 and raises a
     * "wrap-ignored" warning (kui_take_warnings). */
    uint32_t wrap_children;
    float cross_gap;
    /* Non-zero: where focus lands when the modal scope containing this
     * node is entered - the first node in the modal's Tab ring declaring
     * it, instead of the ring's first, so a destructive confirm opens on
     * its Cancel rather than on whichever control comes first. Read on
     * entry only: a Tab press
     * afterwards stands, and the scope re-entered (a nested confirm
     * closing) leaves focus where it was. A node the ring skips
     * (disabled, KUI_ROLE_NONE, not focusable) is not a candidate, and
     * with no candidate the entry is the ring's first node as before. */
    uint32_t initial_focus;
    /* Exit transition (see KuiEnter, which an exit reuses — an exit is an
     * entrance read the other way). With `set` non-zero and a transition_ms,
     * the frame after the view stops declaring this node its subtree is
     * copied out of the last frame that had it and replayed: frozen where
     * layout left it, painted on top of everything and outside every clip,
     * and inert — no clicks, no Tab stop, no access row — while the slots
     * `set` names ease from where they were to these values. Then it is
     * dropped; so is a ghost whose key the view declares again, so a toast
     * dismissed and re-shown never doubles. `set` = 0, or no transition_ms,
     * leaves a removed node vanishing at once as before. Needs a stable key.
     * width/height resize the departing node's own box only: what is inside
     * it is a picture and is not laid out again. The store holds 4096 nodes
     * and a frame's removal is judged whole: one that does not fit takes
     * the room from the oldest exits still in flight, and one larger than
     * the budget on its own animates nothing (every node of it vanishes at
     * once) with an "exit-budget" warning for the frame. */
    KuiEnter exit;
    /* KUI_LIVE_*: when the text inside this node changes, a screen reader
     * reads the change without being asked. A node that declares it is
     * semantic, so a plain box marked live is not elided from the access
     * tree; put it on the smallest node holding the message, since
     * everything inside a live node is live. For a one-off with no node
     * behind it, kui_announce is the other half. */
    uint32_t live;
    /* Non-zero, with a non-NULL on_key on kui_open_with: the sink hears
     * releases too, as the same key event with phase="up" (a
     * null `text`, `repeat` false) - for a held-key interaction: WASD,
     * press-and-hold, a key that arms a mode while it is down. A key only
     * comes up where it went down (a release whose press the sink never got
     * resolves nothing), and focus leaving while a key is held delivers the
     * "up" first, so nothing is left stuck down. Zero: presses only, which
     * is what a keymap wants - one that heard both halves would run every
     * binding twice. */
    uint32_t key_up;
    /* What a slider, progress or meter role's position reads as, empty for none (ARIA's
     * aria-valuetext). Without one a reader has only value_now and the
     * range and says a percentage - 25 in [5..60] is "36 percent" - so a
     * value whose unit carries the meaning says it here: "25 minutes". It
     * replaces the number in the reading rather than joining it, and a
     * nudge announces the new text; putting the reading in `label` instead
     * renames the control on every nudge. Copied while the node opens, and
     * read back as KuiAccessNode.value (KUI_ACCESS_HAS_VALUE). */
    KuiStr value_text;
    /* The accessible description (empty = none): the extra sentence a
     * reader says after the name, for what the name cannot say on its own -
     * what a button will do, why a control is disabled, what format a field
     * wants. `tooltip` above is the shorthand that also draws the string and
     * hover-tracks the node; this is the description alone, for a hint that
     * is spoken and never drawn. Both write the one slot and this one is
     * applied second, so it wins over a `tooltip` on the same node. It reads
     * only on a node that reaches the access tree - a role, a label, a
     * control - since a plain box is elided and takes its description with
     * it. Borrowed while the node opens. */
    KuiStr description;
    /* Non-zero: ask for another frame after this one, every frame this node
     * is declared. What a kui_fragment reading `time` needs; opt-in,
     * because it takes the loop off input-driven. One node is enough. */
    uint32_t animate;
    /* Non-zero: paint this node's background in the OS accent colour the
     * host pushed through kui_env_set_system, keeping `bg` where it never
     * said what the accent is. On kui_button_with it takes the hover and
     * pressed shades and the label colour with it, so <button accent> is
     * one field rather than a palette. Appended after ABI 9 without a bump,
     * under the [in] rule as it then stood (see the ABI block). */
    uint32_t accent;
    /* Non-zero: this node is a selection scope. The text of every node
     * inside it is one selectable run, in tree order, and a press-drag
     * across them selects the lot - three labels in a column under one
     * `selectable` select as three lines of one text. Declared on the
     * container
     * and not on each label. The selection is the window's: starting one
     * anywhere clears the last, an editor's included, and kui_copy_text
     * reads whichever exists. Text scrolled out of view inside the scope
     * is still part of it - selection and copy reach it, hit-testing does
     * not. Appended after ABI 11 without a bump, under the [in] rule as
     * it then stood (see the ABI block); zero is not a selection scope,
     * which is what every node was before this. */
    uint32_t selectable;
    /* Force-click message: a press that deepens past the second stage of a
     * Force Touch trackpad over this node emits it with forceclick:{x, y}
     * in it, the point it happened at. Routed like
     * on_context_menu - topmost node, no focus moved, no caret placed, no
     * click - and the ordinary click that press produces still arrives
     * afterwards. Text needs none of this: a force click over an editor or
     * a `selectable` scope selects the word and asks the host for its
     * definition panel. macOS-only in practice, and switchable off there,
     * so nothing may be reachable only this way. Borrowed while the node
     * opens; appended after ABI 11 without a bump, under the [in] rule as
     * it then stood (see the ABI block). */
    const KuiValue *on_force_click;
    /* Non-zero: this node's subtree is a focus region - a Tab ring of its
     * own that the ring outside never enters and that never leaves: a
     * devtools dock, an inspector beside the app. Entered on purpose:
     * kui_focus_region moves focus in (to what the region last held, else
     * its initial_focus, else its first stop) and a press inside it, or a
     * focus on a node in it, enters it too; Tab then walks that ring alone
     * and wraps inside it. A region that stops being declared hands focus
     * back to what the main ring last held. Only the ring is scoped: keys
     * bubble through the boundary to the sink above, the pointer and
     * assistive technology see a plain node, and a `modal` in effect is the
     * ring wherever it sits. Appended after ABI 13 without a bump, under
     * the [in] rule as it then stood (see the ABI block). */
    uint32_t focus_region;
    /* When this node's scrollbars are drawn: KUI_SCROLLBAR_* (the
     * `scrollbar` row's index plus one), 0 for the default, which is
     * KUI_SCROLLBAR_VISIBLE. The three after it style the thumb: its
     * width at rest in logical px (0 = the stock 4; under the pointer or
     * dragged it is 2 px wider), its colour at rest and under the pointer
     * as 0xRRGGBBAA (0 = the theme's scrollbar / scrollbar_active roles).
     * Appended after ABI 13 without a bump, under the [in] rule as it then
     * stood (see the ABI block). */
    uint32_t scrollbar;
    float scrollbar_width;
    uint32_t scrollbar_color;
    uint32_t scrollbar_active_color;
    /* Non-zero: scroll anchoring on a scrolling node (CSS's overflow-anchor):
     * the first child in view keeps its place on screen when the content
     * before it changes size - a chat that prepends history, a log that
     * inserts above the viewport. The child is found by key, so give the
     * rows stable keys; on the scroll axis that is the node's main axis
     * only. Appended after ABI 14 without a bump, under the [in] rule as
     * it then stood (see the ABI block). */
    uint32_t anchor;
    /* Scroll message: the wheel over this node emits it with scroll:{x, y,
     * dx, dy, lines, zoom?} in it instead of scrolling anything - dx/dy the
     * delta in logical px as the driver reported it (positive dy is the
     * wheel rolling up), x/y the pointer, lines the whole lines a `cells`
     * grid's delta covers (positive = later history, the sign origin_line
     * grows in; the fraction is carried to the next notch) and null on
     * any other node. The node takes the wheel: it reaches no scroller
     * above it, and a scroller inside it still wins. The core moves
     * nothing - a grid re-declares origin_line, a canvas zooms. A
     * drag-select held past a grid's top or bottom edge arrives here too,
     * once a frame with the lines that frame scrolled by, and a trackpad's
     * pinch with zoom, the magnification (kui_input_pinch). Borrowed while
     * the node opens. */
    const KuiValue *on_scroll;
    /* Drop-zone message: files dragged in from the OS over this node emit
     * it with drop:{phase:"enter"|"move"|"leave"|"drop", paths, x, y} in
     * it - paths the OS paths as strings, x/y the pointer in logical
     * viewport coordinates (absent on leave). The zone under the files is
     * the topmost zone by paint order: a node inside a zone is the zone's,
     * and a node that is no zone and has none enclosing it is looked past,
     * so an overlay shown on enter cannot make the zone lose the files. No
     * leave follows a drop. Borrowed while the node opens. ABI 18. */
    const KuiValue *on_drop;
    /* Background while dragged files are over this node, 0xRRGGBBAA (0 =
     * none): wins over pressed_bg, focus_bg and hover_bg, clears when they
     * leave, land or the drag is cancelled; eases with transition. ABI 18. */
    uint32_t drop_bg;
    /* Not read since ADR 0074: a KUI_FLOAT_PARENT float takes its parent's
     * clip, as a child does, whatever this says - what non-zero asked for
     * at ABI 19. A float that must leave every ancestor's clip sets
     * float_escape (at the end). ABI 19. */
    uint32_t float_clip;
    /* Width over height (aspectRatio, CSS's aspect-ratio); 0 = none. It
     * sizes the axis left fit: a fit height is the final width over the
     * ratio, a fit width under a fixed height is that height times it.
     * With both axes declared it has nothing to set ("aspect-ignored").
     * The derived axis is neither shrunk nor fitted to the children.
     * ABI 19. */
    float aspect_ratio;
    /* Non-zero: a checkbox that is neither on nor off - the select-all box
     * over a partial selection. Read as mixed whatever
     * `checked` says (KUI_ACCESS_MIXED), drawn as a dash by kui_checkbox.
     * ABI 19. */
    uint32_t mixed;
    /* A slider's step, present when KUI_VALUE_STEP is in value_set: how far
     * an arrow moves it and the grid the pointer snaps to (default a
     * hundredth of the range). ABI 19. */
    float value_step;
    /* The change message (NULL = none). On a KUI_ROLE_SLIDER node the core
     * turns a press into the value under the pointer, a drag into each new
     * step, the arrows (and assistive technology's increment, decrement
     * and set value) into one value_step, PageUp / PageDown into ten and
     * Home / End into the ends - clamped and snapped - and emits this
     * message with change:{value, phase:"move"|"end"} in it. Proposed,
     * never applied: declare the value as value_now. A slider without one
     * cannot be moved (slider-without-handler). On an editor (ADR 0047) an
     * edit arrives as this message with change:{text} in it, the whole
     * text after the edit - kui_text_edit, or a custom editor's set value.
     * Borrowed while the node opens. ABI 19. */
    const KuiValue *on_change;
    /* Non-zero: paint the background, border, shadow and fragment with
     * each edge on a whole physical pixel (pixelSnap), rounded on its own from where
     * layout put it, as a text's span backgrounds are. Snapped boxes that
     * share an edge in layout, and one beside a text's background, meet
     * on one pixel line with no seam. Zero, the default, draws the box
     * where layout put it, so a 1 px gap between boxes is there at any
     * scale. Layout, hit-testing, the clip and the children are untouched.
     * ABI 20. */
    uint32_t pixel_snap;
    /* Non-zero: a press on this node, or anywhere inside it, leaves
     * keyboard focus where it was (keepFocus): a toolbar button or a
     * divider that acts without taking the keyboard from the key sink
     * that had it. Its click, drag and hover are unchanged; Tab and
     * assistive technology still reach it. ABI 20. */
    uint32_t keep_focus;
    /* Focus entering or leaving this node's subtree - the node, or anything
     * focused inside it - emits this message with focus:{phase:"in"|"out",
     * by} in it, by being "pointer", "keyboard", "assistive" or "program" (onFocus).
     * Makes nothing focusable. Borrowed while the node opens. ABI 20. */
    const KuiValue *on_focus;
    /* On a table (dir = KUI_TABLE): grid lines of this 0xRRGGBBAA colour
     * down the middle of each gap between its columns and across each gap
     * between its rows, under its cells (rules); 0 draws none. rule_w is
     * their width in logical px, 0 meaning 1. ABI 20. */
    uint32_t rules;
    float rule_w;
    /* The non-primary buttons as events (onButton): a press
     * of a button in `buttons` over this node, or over a descendant that
     * claims no such button, emits this message with button:{phase:"press",
     * button, x, y, clicks} in it, and the button is captured by it until
     * released - every pointer move while held is phase "move", the
     * release phase "release", on this node wherever the pointer is.
     * `button` is "secondary", "middle" or a further button's number
     * (KUI_MOUSE_OTHER + n); on a cells grid each event's button carries
     * cell:{row, col}. A claimed secondary press is this instead of a
     * contextmenu event and the stock menu. It moves no focus. Borrowed
     * while the node opens. ABI 20. */
    const KuiValue *on_button;
    /* Which buttons on_button claims, as KUI_BUTTONS_* bits; 0 (the zeroed
     * field) is all three. ABI 20. */
    uint32_t buttons;
    /* A scroll gesture that starts over this scroller while it is at its
     * limit that way: 0 (the zeroed field) or
     * KUI_OVERSCROLL_AUTO passes it on to the scroller around it in the
     * tree, KUI_OVERSCROLL_CONTAIN keeps it here, moving nothing. Only on the axes the node scrolls.
     * ABI 20. */
    uint32_t overscroll;
    /* Which axes on_scroll takes: 0 (the zeroed field) or
     * KUI_SCROLL_AXES_BOTH, _X or _Y. A gesture on an axis the node does not
     * take passes it by, to the scroller around it - a terminal scrolling
     * its history says Y. ABI 20. */
    uint32_t scroll_axes;
    /* Non-zero, with on_key: the modifier and lock keys arrive as keys of
     * their own - codes "shift", "ctrl", "alt", "super",
     * "capslock", "numlock", "scrolllock", the side in `location`
     * ("left" / "right"). Zero: a modifier is only ever held, in the next
     * key's shift/ctrl/alt/super and the modifiers event, so a keymap
     * mid-sequence never reads a Shift as a key. ABI 21. */
    uint32_t modifier_keys;
    /* The clamps as size expressions: a KUI_FIXED,
     * KUI_PERCENT or KUI_CALC sizing (kui_size_*) here replaces the float
     * of the same name, resolved by layout against the parent's content
     * box - max_w_size = kui_size_pct(90) is "never wider than 90% of my
     * parent". Zeroed (KUI_FIT), the float holds. ABI 22. */
    KuiSizing min_w_size, max_w_size, min_h_size, max_h_size;
    /* How far a spring overshoots, up to 0.9 (held there): in place of a
     * KUI_EASE_SPRING-family easing's own bounce, and on a timed easing it
     * makes the transition a spring. Zero is the easing's own - a spring
     * with no bounce at all is KUI_EASE_SMOOTH. ABI 23. */
    float bounce;
    /* A gradient over bg, under the border and the children (see
     * KuiGradient); NULL paints none. ABI 24. */
    const KuiGradient *gradient;
    /* The modifiers on_scroll is for, as KUI_KMOD_* bits (scrollMods):
     * with any set, the node hears only a scroll gesture that began with
     * one of them held, and hears it ahead of every scroll container and
     * every on_scroll that names none, wherever under the pointer the
     * gesture began - a Ctrl-wheel zoom declared on the root, heard over a
     * list that then does not scroll. Any other wheel passes the node by,
     * and scrolls it if it is a scroll container too. Its scroll events
     * carry `mods`. 0
     * (the zeroed spec): a handler like any other. ABI 25. */
    uint32_t scroll_mods;
    /* Blur what was drawn beneath this node, inside its rounded box, by
     * this radius in logical px - CSS's backdrop-filter: blur(), the
     * radius its standard deviation (backdropBlur). What blurs is
     * everything painted before the node - ancestors, siblings under it,
     * content scrolling beneath it, the window's backdrop - and the node's
     * own bg, border and children paint over it, so a translucent bg
     * (0xffffff40) makes frosted glass. Clipped as the node is, faded by
     * its opacity. The display list carries it as a KUI_QUAD_BACKDROP.
     * 0 (the zeroed spec): none. ABI 26. */
    float backdrop_blur;
    /* A turn of the node and everything under it, in turns clockwise
     * (0.25 is a quarter turn right), about its pivot, after layout
     * (rotate, docs/adr/0043-a-node-turns-about-its-pivot.md). Paint-only:
     * the node takes the room its upright self takes, and what it draws,
     * clips and hits turns. Tweens with transition_ms, as one slot with
     * scale. 0 (the zeroed spec): none. ABI 27. */
    float rotate;
    /* A uniform scale about the pivot (scale). 0, the zeroed spec, is 1:
     * a scale of nothing is opacity's job. ABI 27. */
    float scale;
    /* With KUI_PIVOT_X / KUI_PIVOT_Y in pivot_set, pivot_x / pivot_y are
     * where the turn and the scale are about, as fractions of the box
     * (pivotX / pivotY): 0 the left or top edge, 0.5 the middle, 1 the
     * right or bottom edge. An axis not set keeps the centre, so a pivot
     * at the top-left corner stays expressible. ABI 27. */
    uint32_t pivot_set;
    float pivot_x, pivot_y;
    /* How many times the keyframes cycle runs (iterations, backlog F133):
     * a finite cycle plays from the first frame the node is declared with
     * it, holds its first stop through delay_ms, rests where its last
     * iteration ended and then owes no frame. A fraction ends partway
     * through one. 0 (the zeroed spec): for ever. ABI 27. */
    float iterations;
    /* Non-zero: paint this node and its subtree after its siblings, over
     * any of them it overlaps, and take the press there (overSiblings) - a tab
     * gliding past its neighbour under slide stays on top whichever way
     * it moved. Only the sibling order changes: the parent paints under
     * it, what follows the parent over it, and a float still opens above
     * it. Two such siblings paint in tree order among themselves. ABI 31. */
    uint32_t over_siblings;
    /* An editor's handler rows beside on_change (ADR 0047; NULL = none,
     * and an editor without a row sends nothing for it). on_submit: a
     * field's Enter, arriving as this message as declared. on_cancel:
     * Escape letting go of the editor - a draft abandoned - as declared.
     * on_boundary: an editing key that met the edge of the text and did
     * nothing, as this message with boundary:{key, edge, word, doc, ctrl} in it
     * (key "up" | "down" | "left" | "right" | "backspace" | "delete",
     * edge "start" | "end"). Borrowed while the node opens. ABI 33. */
    const KuiValue *on_submit;
    const KuiValue *on_cancel;
    const KuiValue *on_boundary;
    /* A row chosen from a menu kui_open_menu opened on this node: this
     * message with menu:{role, item} in it. A node without one hears no
     * choice; kui_select declares its own. Borrowed while the node opens.
     * ABI 33. */
    const KuiValue *on_menu;
    /* On a `selectable` scope: a copy that reached rows a virtual list has
     * not built, as this message with selectionrange:{from:{index, byte},
     * to:{index, byte}} in it; answer it with kui_answer_selection_range.
     * NULL: the event arrives as {selectionrange: ...} alone. Borrowed
     * while the node opens. ABI 33. */
    const KuiValue *on_selection_range;
    /* Non-zero: drawn only while its anchor - the nearest ancestor with a
     * hit region of its own, an on_click row or a hoverable group header -
     * is hovered (the pointer over it or anything inside it), holds a press
     * begun inside it or holds keyboard-visible focus inside it, and while
     * focus of any kind is inside the node itself (revealOnHover,
     * docs/adr/0051-a-node-shown-while-its-row-is-hovered.md). Hidden is
     * opacity 0, eased by transition_ms: the node keeps its room, its hit
     * regions and its place in the access tree and the Tab ring. ABI 35. */
    uint32_t reveal_on_hover;
    /* Non-zero: the floats under this node, at any depth, paint in tree
     * order, the last declared on top, worked out again every frame,
     * instead of in the order they opened (floatsInOrder) - a canvas whose
     * items are floats stacks them as its document does. As a group they
     * keep their place in the stack among the floats outside the node; the
     * hover hint a tooltip floats goes over them. The hit test reads the
     * same order. ABI 36. */
    uint32_t floats_in_order;
    /* The message the data rows in view arrive as (onRange, docs/adr/
     * 0065-a-data-channel.md): on a node whose children carry data indices,
     * range: {first, last} - the least and greatest index among its children
     * inside its box - after the frame that first lays it out and whenever
     * either changes. A borrowed KuiValue*, cloned while the node opens;
     * NULL for none. Needs a stable key. ABI 38. */
    const KuiValue *on_range;
    /* The core focus ring's colour here and below (focusRing, backlog
     * C93): the nearest declaration on the focused node - a control, a
     * focusable box, an on_key sink - or above it wins, else the theme's.
     * 0 for none; a colour with no alpha but 0 (0xffffff00) turns the
     * ring off. ABI 39, appended (816 bytes on 64-bit). */
    uint32_t focus_ring;
    /* A row wrapped into equal columns, as many as fit at this width or
     * more, every child a column wide (minColumn, docs/adr/
     * 0069-props-by-condition.md); 0 for none. ABI 39. */
    float min_column;
    /* Non-zero: not laid out and not drawn - no room, no paint, no input,
     * out of the access tree and the Tab ring - with the node's keys and
     * retained state kept (hidden, ADR 0069). ABI 39. */
    uint32_t hidden;
    /* The message a change of the matched own-size and window `when`
     * entries arrives as, query: {matched, width, height} (onQuery, ADR
     * 0069). A borrowed KuiValue*, cloned while the node opens; NULL for
     * none. ABI 39. */
    const KuiValue *on_query;
    /* The node's `when` list (ADR 0069): a borrowed KuiValue list of maps,
     * each the conditions it tests - width / height ({below, above,
     * band}), window, dark, light, reduced_motion, contrast, platform,
     * scale, hovered, pressed, focused, focus_visible, disabled, selected
     * - and the props it sets, by their schema names in either spelling
     * (gap, bg, pad, dir, hidden, ...). Every matching entry applies in
     * order over the node's own props; the core resolves them, so the view
     * is not re-run for a resize, a theme switch or a hover. NULL for
     * none. ABI 39 (840 bytes on 64-bit). */
    const KuiValue *when;
    /* The message a type-ahead search arrives as on a list or table
     * composite when none of the rows the frame built matched it
     * (onTypeahead, ADR 0070): typeahead: {text} in it. Answer with
     * kui_answer_typeahead. A borrowed KuiValue*, cloned while the node
     * opens; NULL for none. ABI 39, appended (848 bytes on 64-bit). */
    const KuiValue *on_typeahead;
    /* On a windowed list or table composite: the data row Tab enters it on
     * (activeIndex, ADR 0070), a KuiValue holding a whole number, reached
     * for when the frame did not build it; it wins over the row focus last
     * held there. NULL for none. ABI 39, appended (856 bytes on 64-bit). */
    const KuiValue *active_index;
    /* Non-zero: the keyframes cycle is essential motion - a spinner, an
     * under-way bar - and keeps running when the user asked for reduced
     * motion (essentialMotion, backlog C107); zero, a cycle that runs for
     * ever holds still there and a finite one rests where it ends. ABI 39,
     * appended (864 bytes on 64-bit). */
    uint32_t essential_motion;
    /* How far the node and its subtree are moved from where layout put
     * them, logical px (dx / dy, backlog C105): drawn, hit and read there
     * on whole pixels, the room it takes its place's; eased by
     * transition_ms, and settable by a `when` entry. 0 for none. ABI 39,
     * appended (872 bytes on 64-bit). */
    float dx, dy;
    /* Non-zero: on_click arrives on the primary press, and the press
     * carries on into what it opens (opensOnPress, backlog C108) - released
     * over a menuItem row of the menu it put up, that row is clicked; on
     * the node, or before moving, the menu stays open; elsewhere after
     * moving, the modal is dismissed. A native pop-up button's press, drag
     * and release. ABI 39, appended (872 bytes on 64-bit). */
    uint32_t opens_on_press;
    /* The message a composite container (a list, a table, a menu, a radio
     * group, a tab list) hears a key its focused item does not claim as
     * (onItemKey, backlog C120): Delete, Backspace, Enter on an item with
     * nothing to press - not the keys the composite moves with, Tab,
     * Escape or a chord - with itemkey: {the key event's fields, item,
     * index, column?} in it. The container stays no Tab stop. A borrowed
     * KuiValue*, cloned while the node opens; NULL for none. ABI 39,
     * appended (880 bytes on 64-bit). */
    const KuiValue *on_item_key;
    /* The colour of every text under the node that names none (textColor,
     * backlog C130), as a box's CSS color is inherited: the nearest
     * declaration above a text wins, else the theme's foreground; a `when`
     * entry may set it. 0 for none. ABI 39, appended (888 bytes on
     * 64-bit). */
    uint32_t text_color;
    /* Non-zero: a KUI_FLOAT_PARENT float leaves every ancestor's clip - a
     * menu, a popover or a tooltip hung off a control in a scroller shows
     * whole past the scroller's edge (escape, ADR 0074). Zero, it is cut
     * where a child of its parent would be: by the nearest box above it
     * that clips or scrolls, and hit only there; it still paints as a
     * layer over its in-flow siblings. A KUI_FLOAT_VIEWPORT float leaves
     * either way; a kui_line, kui_polygon or kui_path in its parent's box
     * never does. kui_spec_float_preset clears it with the other float
     * fields. ABI 39, appended into the tail padding (888 bytes on
     * 64-bit). */
    uint32_t float_escape;
    /* A stretch across and down along the node's own axes, before its
     * turn, about its pivot, multiplying scale (scaleX / scaleY, backlog
     * C149): paint-only as scale is, eased by transition_ms. A glyph or a
     * stroke inside is stretched with it. 0 is 1, as scale's is. ABI 41,
     * appended (912 bytes on 64-bit). */
    float scale_x, scale_y;
    /* What a host's kui_hit and kui_pointer_wants count this box as
     * (hostHit, backlog F233): 0 (the zeroed field) or KUI_HOST_HIT_AUTO
     * blocks the world where kui takes the pointer or the box paints (a
     * background, a border, an image); KUI_HOST_HIT_BLOCK blocks wherever
     * the box is, painted or not; KUI_HOST_HIT_PASS lets the pointer
     * through a painted box - a damage flash, a vignette. A node kui takes
     * the pointer on blocks whatever this says. kui's own hit testing is
     * unchanged. ABI 42, appended (920 bytes on 64-bit). */
    uint32_t host_hit;
    /* Non-zero retains the rect for kui_layout_of without requiring
     * an event handler (trackLayout). ABI 43. */
    uint32_t track_layout;
    /* Non-zero with on_key focuses this sink on a primary press inside
     * it, preserving normal pointer selection (keepKeyboard). ABI 44. */
    uint32_t keep_keyboard;
    /* A list item or cell with checked != 0 is checked. Set checked_set
     * with checked == 0 to announce unchecked. Omit both for a plain row.
     * multiselectable declares a list or table that allows more than one
     * selected row. Both fields were added in ABI 45. */
    uint32_t checked_set;
    uint32_t multiselectable;
} KuiSpec;

/* KuiSpec.pivot_set bits: which of pivot_x / pivot_y hold. ABI 27. */
enum {
    KUI_PIVOT_X = 1u << 0,
    KUI_PIVOT_Y = 1u << 1,
};

/* Size expressions, built from parts so nothing is parsed:
 *
 *     s.width = kui_size_clamp(kui_size_px(400), kui_size_pct(80),
 *                              kui_size_px(1000));
 *
 * is 80% of the parent's content box, never under 400 nor over 1000 (the
 * minimum wins over the maximum, as CSS's clamp() has it). Each returns a
 * KuiSizing already reduced: a length is KUI_FIXED, a lone percentage
 * KUI_PERCENT, anything that depends on the room KUI_CALC. An argument
 * that is not a size (KUI_FIT, KUI_GROW) makes the result KUI_FIT.
 * kui_size_parse reads a spelling - "fit", "grow", "120", "50%",
 * "clamp(400px, 80%, 1000px)", nested min()/max() - into *out, false for
 * one that is not. A KUI_CALC names an entry in a table of at most 65536
 * distinct expressions, which the process shares and never empties: build
 * one per layout, not one per frame. Past it a new expression reduces to
 * KUI_FIT (kui_size_parse says true and writes KUI_FIT), a clamp to none,
 * and the context warns "size-expressions-full" once. */
KuiSizing kui_size_px(float px);
KuiSizing kui_size_pct(float percent);
KuiSizing kui_size_min(const KuiSizing *args, size_t n);
KuiSizing kui_size_max(const KuiSizing *args, size_t n);
KuiSizing kui_size_clamp(KuiSizing lo, KuiSizing target, KuiSizing hi);
bool kui_size_parse(KuiStr s, KuiSizing *out);

/* When a scrolling node's bars are drawn (KuiSpec.scrollbar): the schema
 * index plus one, so zero is the default. VISIBLE draws the stock overlay
 * thumb whenever the content overflows; HIDDEN draws none and takes no
 * press on the track (the wheel, the keyboard, kui_reveal and the caret
 * still scroll); AUTO shows the bar while the scroll state is changing -
 * the offset or the extent moved, the pointer is on the track, a thumb is
 * dragged - and for a second after, then fades it out over a quarter of
 * one, asking for frames from the last change until it has faded (and
 * none while the pointer holds it). AUTO needs the driver's clock
 * (kui_set_time) and is VISIBLE without one. */
enum {
    KUI_SCROLLBAR_VISIBLE = 1,
    KUI_SCROLLBAR_HIDDEN = 2,
    KUI_SCROLLBAR_AUTO = 3,
};

/* KuiSpec.overscroll and KuiSpec.scroll_axes: the schema
 * index plus one, so zero is the default - auto, and both axes. */
enum {
    KUI_OVERSCROLL_AUTO = 1,
    KUI_OVERSCROLL_CONTAIN = 2,
};
enum {
    KUI_SCROLL_AXES_BOTH = 1,
    KUI_SCROLL_AXES_X = 2,
    KUI_SCROLL_AXES_Y = 3,
};
/* KuiSpec.host_hit: the schema index plus one, so zero is auto. ABI 42. */
enum {
    KUI_HOST_HIT_AUTO = 1,
    KUI_HOST_HIT_BLOCK = 2,
    KUI_HOST_HIT_PASS = 3,
};

/* Disclosure state (KuiSpec.expanded): the schema index plus one, so zero
 * can mean "this node does not expand". */
enum {
    KUI_EXPANDED_COLLAPSED = 1,
    KUI_EXPANDED_EXPANDED = 2,
};

/* Live-region politeness (KuiSpec.live, KuiAnnouncement.live): the schema
 * index itself, not the index plus one — unlike a disclosure, "not a live
 * region" is what a zeroed field already means, so there is no unset state
 * to reserve zero for. */
enum {
    KUI_LIVE_OFF = 0,
    KUI_LIVE_POLITE = 1,
    KUI_LIVE_ASSERTIVE = 2,
};

/* Pointer shapes (KuiSpec.cursor), and what kui_cursor_shape answers with. */
enum {
    KUI_CURSOR_DEFAULT = 1, KUI_CURSOR_TEXT, KUI_CURSOR_POINTER,
    KUI_CURSOR_GRAB, KUI_CURSOR_GRABBING, KUI_CURSOR_NOT_ALLOWED,
    KUI_CURSOR_EW_RESIZE, KUI_CURSOR_NS_RESIZE, KUI_CURSOR_NWSE_RESIZE,
    KUI_CURSOR_NESW_RESIZE,
};

/* Roles (KuiSpec.role, KuiAccessNode.role). Declarable on any node:
 * KUI_ROLE_NONE through KUI_ROLE_GROUP, plus KUI_ROLE_TEXT_INPUT,
 * KUI_ROLE_MULTILINE_TEXT_INPUT and KUI_ROLE_LINE (which an app that
 * draws its own text declares to make a key sink an editor and to mark
 * that editor's lines), the three composite roles appended later,
 * KUI_ROLE_RADIO_GROUP through KUI_ROLE_MENU_ITEM, the table's,
 * KUI_ROLE_TABLE through KUI_ROLE_ROW_HEADER, and the read-only bars,
 * KUI_ROLE_PROGRESS and KUI_ROLE_METER. A role can only be
 * appended (KUI_ROLE_* is the position in Rust's Role::ALL plus one, and
 * the Lua and Node wires carry the same index), so what is declarable is
 * a list rather than a range. The rest the core derives from what a node
 * is.
 *
 * KUI_ROLE_RADIO_GROUP, KUI_ROLE_TAB_LIST, KUI_ROLE_MENU and KUI_ROLE_LIST
 * are the composite containers: one holding focusable KUI_ROLE_RADIO,
 * KUI_ROLE_TAB, KUI_ROLE_MENU_ITEM or KUI_ROLE_LIST_ITEM children is a
 * single Tab stop with the arrow keys moving inside it; and KUI_ROLE_TABLE
 * is one too when a cell takes focus, its KUI_ROLE_CELLs (and the header
 * cells, KUI_ROLE_COLUMN_HEADER and KUI_ROLE_ROW_HEADER) in KUI_ROLE_ROWs,
 * Left/Right along a row and Up/Down between rows (ADR 0070). Nothing declares
 * that:
 * the core derives it from the roles and from which nodes are focusable. */
enum {
    KUI_ROLE_NONE = 1, KUI_ROLE_BUTTON, KUI_ROLE_CHECKBOX, KUI_ROLE_RADIO,
    KUI_ROLE_SWITCH, KUI_ROLE_SLIDER, KUI_ROLE_TAB, KUI_ROLE_TAB_LIST,
    KUI_ROLE_LINK, KUI_ROLE_HEADING, KUI_ROLE_LIST, KUI_ROLE_LIST_ITEM,
    KUI_ROLE_IMAGE, KUI_ROLE_DIALOG, KUI_ROLE_GROUP,
    KUI_ROLE_WINDOW, KUI_ROLE_TITLE_BAR, KUI_ROLE_STATIC_TEXT,
    KUI_ROLE_TEXT_INPUT, KUI_ROLE_MULTILINE_TEXT_INPUT, KUI_ROLE_SCROLL_VIEW,
    KUI_ROLE_LINE,
    KUI_ROLE_RADIO_GROUP, KUI_ROLE_MENU, KUI_ROLE_MENU_ITEM,
    KUI_ROLE_TERMINAL, /* derived from kui_cells; its rows are the value */
    KUI_ROLE_PASSWORD_INPUT, /* derived from a KUI_EDIT_SECURE editor; its
                                value is the bullets it draws */
    KUI_ROLE_TABLE, KUI_ROLE_ROW, KUI_ROLE_CELL, /* a table of cells (ADR
                                0070): cells in rows; one Tab stop, the
                                arrows moving in two dimensions, when a
                                cell takes focus */
    KUI_ROLE_COLUMN_HEADER, KUI_ROLE_ROW_HEADER,
    KUI_ROLE_PROGRESS, KUI_ROLE_METER, /* read-only bars (backlog F267):
                                value_now / value_min / value_max and
                                value_text are their position, read as a
                                slider's; no focus. A KUI_ROLE_PROGRESS
                                without KUI_VALUE_NOW is busy (kui_progress) */
};

/* How a composite container arranges its items
 * (KuiAccessNode.orientation, 0 = unset). Derived from the container's
 * own KuiSpec.dir and never declared: the layout is what arranges the
 * items. An announcement, not a gate — both arrow pairs move inside a
 * composite whatever this says. */
enum {
    KUI_ORIENTATION_HORIZONTAL = 1,
    KUI_ORIENTATION_VERTICAL = 2,
};
/* Which of KuiSpec.value_now / value_min / value_max / caret /
 * selection_anchor are set, and whether the caret is solid (no caret to
 * blink; see KuiSpec.caret). */
enum {
    KUI_VALUE_NOW = 1u << 0,
    KUI_VALUE_MIN = 1u << 1,
    KUI_VALUE_MAX = 1u << 2,
    KUI_VALUE_CARET = 1u << 3,
    KUI_VALUE_ANCHOR = 1u << 4,
    KUI_VALUE_CARET_SOLID = 1u << 5,
    KUI_VALUE_STEP = 1u << 6, /* value_step holds */
};
/* Actions assistive technology can request (KuiAccessNode.actions bits,
 * kui_input_access). */
enum {
    KUI_ACCESS_CLICK = 1u << 0,
    KUI_ACCESS_FOCUS = 1u << 1,
    KUI_ACCESS_BLUR = 1u << 2,
    KUI_ACCESS_SET_VALUE = 1u << 3,
    KUI_ACCESS_INCREMENT = 1u << 4,
    KUI_ACCESS_DECREMENT = 1u << 5,
    KUI_ACCESS_SCROLL_INTO_VIEW = 1u << 6,
    KUI_ACCESS_SCROLL_UP = 1u << 7,
    KUI_ACCESS_SCROLL_DOWN = 1u << 8,
    KUI_ACCESS_SCROLL_LEFT = 1u << 9,
    KUI_ACCESS_SCROLL_RIGHT = 1u << 10,
    KUI_ACCESS_SET_TEXT_SELECTION = 1u << 11,
    KUI_ACCESS_REPLACE_SELECTED_TEXT = 1u << 12,
};
/* KuiAccessNode.flags: which optional fields hold, and state. */
enum {
    KUI_ACCESS_HAS_VALUE = 1u << 0,
    KUI_ACCESS_HAS_SELECTION = 1u << 1,
    KUI_ACCESS_FOCUSED = 1u << 2,
    KUI_ACCESS_CHECKED_SET = 1u << 3,
    KUI_ACCESS_CHECKED = 1u << 4,
    KUI_ACCESS_HAS_NUMBER = 1u << 5,
    KUI_ACCESS_HAS_MIN = 1u << 6,
    KUI_ACCESS_HAS_MAX = 1u << 7,
    KUI_ACCESS_HAS_SCROLL = 1u << 8,
    KUI_ACCESS_HAS_TEXT_SELECTION = 1u << 9,
    KUI_ACCESS_DISABLED = 1u << 10, /* declared disabled: inert, not a Tab stop */
    KUI_ACCESS_MODAL = 1u << 11,    /* the frame's modal surface (aria-modal) */
    /* Whether the node has a selected state at all, and what it is. */
    KUI_ACCESS_SELECTED_SET = 1u << 12,
    KUI_ACCESS_SELECTED = 1u << 13,
    /* Whether the node expands, and whether it is open. */
    KUI_ACCESS_EXPANDED_SET = 1u << 14,
    KUI_ACCESS_EXPANDED = 1u << 15,
    /* pos_in_set holds (on an item), set_size holds (on its container). */
    KUI_ACCESS_HAS_POS_IN_SET = 1u << 16,
    KUI_ACCESS_HAS_SET_SIZE = 1u << 17,
    /* The node declared KuiSpec.live, and which politeness. Two flag bits
     * rather than a `live` field: KuiAccessNode is [out[]], so the host
     * allocates the array and appending to it would be an ABI break. */
    KUI_ACCESS_LIVE_POLITE = 1u << 18,
    KUI_ACCESS_LIVE_ASSERTIVE = 1u << 19,
    /* A checkbox that is neither on nor off (KuiSpec.mixed); beside
     * KUI_ACCESS_CHECKED_SET, and outranking KUI_ACCESS_CHECKED. */
    KUI_ACCESS_MIXED = 1u << 20,
    /* A table's rows and columns, and a list's rows (ADR 0070): which of
     * KuiAccessNode.row_index / column_index / row_count / column_count
     * hold. CELLS_FOCUS is a table one of whose cells takes focus, and its
     * rows and cells: a composite, which a reader is told is a grid. */
    KUI_ACCESS_HAS_ROW_INDEX = 1u << 21,
    KUI_ACCESS_HAS_COLUMN_INDEX = 1u << 22,
    KUI_ACCESS_HAS_ROW_COUNT = 1u << 23,
    KUI_ACCESS_HAS_COLUMN_COUNT = 1u << 24,
    KUI_ACCESS_CELLS_FOCUS = 1u << 25,
    KUI_ACCESS_MULTISELECTABLE = 1u << 26,
};

/* [out[]] One queued announcement (kui_take_announcements): something to say
 * once, with no node behind it. `live` is KUI_LIVE_POLITE or
 * KUI_LIVE_ASSERTIVE, never KUI_LIVE_OFF. Strings are borrowed until the
 * next kui_take_announcements on the context. */
typedef struct KuiAnnouncement {
    KuiStr text;
    uint32_t live;
} KuiAnnouncement;

/* [out[]] One node of the access tree (kui_access_tree): what assistive technology
 * sees. Plain boxes are elided, so `parent` is the nearest semantic
 * ancestor (0 for the root). Rects are logical px in viewport coordinates,
 * cut to the clip the node is drawn under: a node wholly clipped away is a
 * zero-size rect on the clip's edge, still in the tree and actionable.
 * Strings are borrowed until the next kui_access_tree on the context. */
typedef struct KuiAccessNode {
    uint64_t key;
    uint64_t parent;
    uint32_t origin;
    uint32_t role;    /* KUI_ROLE_* */
    uint32_t flags;   /* KUI_ACCESS_HAS_* / FOCUSED / CHECKED / SELECTED / EXPANDED */
    uint32_t actions; /* KUI_ACCESS_* the node accepts */
    KuiStr name;
    KuiStr description;
    /* The node's one string value (KUI_ACCESS_HAS_VALUE): an editor's text,
     * or a slider's, progress bar's or meter's value_text - one that named
     * its reading reads as that string instead of its number. */
    KuiStr value;
    float x, y, w, h;
    uint32_t caret, selection_start, selection_end; /* byte offsets into value */
    /* A slider's, a progress bar's or a meter's position and range. */
    float value_now, value_min, value_max;
    float scroll_x, scroll_y, scroll_max_x, scroll_max_y; /* a scroll view's offsets */
    /* An editor's caret (focus_*) and the selection's other end (anchor_*)
     * as run positions (KUI_ACCESS_HAS_TEXT_SELECTION): a run key from
     * kui_access_runs and a character index into that run. */
    uint64_t anchor_run;
    uint32_t anchor_char;
    uint64_t focus_run;
    uint32_t focus_char;
    uint32_t run_count; /* how many runs kui_access_runs returns */
    /* "3 of 7", derived from the list or tab list holding this node: the
     * item's zero-based ordinal (KUI_ACCESS_HAS_POS_IN_SET) and, on that
     * container, how many items it holds (KUI_ACCESS_HAS_SET_SIZE). The
     * count sits on the container, not on each item, which is how
     * AccessKit models a set (ARIA repeats aria-setsize on every item). */
    uint32_t pos_in_set;
    uint32_t set_size;
    /* How a composite container arranges its items (KUI_ORIENTATION_*,
     * 0 = unset: this node is not one). Derived from its own dir. */
    uint32_t orientation;
    /* Where the node sits in a table, zero-based (ADR 0070): a cell's and
     * a row's row (a windowed table's or list's row its data index), a
     * cell's column - which links it to the KUI_ROLE_COLUMN_HEADER above -
     * and on the table its row count (a windowed one's rowCount) and its
     * longest row. A list's items carry row_index and the list row_count.
     * KUI_ACCESS_HAS_ROW_INDEX and its three neighbours say which hold.
     * ABI 39, appended. */
    uint32_t row_index;
    uint32_t column_index;
    uint32_t row_count;
    uint32_t column_count;
} KuiAccessNode;

/* [out[]] One laid-out run of an editor's text (kui_access_runs): what a screen
 * reader reads by character and word. `text` ends with "\n" (a character
 * of zero width) when the line continues into another; `line` is a
 * buffer line (a KUI_ROLE_LINE ordinal for a custom editor) and
 * start/end the run's byte range in that line's text. The rect is cut to
 * the clip the text is drawn under, as a node's is; character positions
 * are relative to x, so they still land where each character is drawn. Arrays and strings are borrowed until the next
 * kui_access_tree / kui_access_runs on the context. */
typedef struct KuiAccessRun {
    uint64_t key;
    uint32_t line, start, end;
    KuiStr text;
    float x, y, w, h;
    uint32_t char_count;
    const uint8_t *char_lengths;
    const float *char_positions;
    const float *char_widths;
    uint32_t word_start_count;
    const uint8_t *word_starts;
    uint32_t rtl;
} KuiAccessRun;

/* [out] What text measures (kui_measure_text): logical px at the scale of
 * the current or last frame; `lines` after wrapping. */
typedef struct KuiTextMetrics {
    uint32_t size; /* = sizeof(KuiTextMetrics) in, bytes filled out */
    float width, height;
    uint32_t lines;
} KuiTextMetrics;
#define KUI_TEXT_METRICS_INIT ((KuiTextMetrics){ .size = sizeof(KuiTextMetrics) })

/* [in] One cell of a kui_cells grid: a Unicode scalar, colours as
 * 0xRRGGBBAA (bg 0 = none), KUI_CELL_* bits. Travels as an array, so a
 * change here is an ABI bump. */
typedef struct KuiCell {
    uint32_t ch, fg, bg, flags;
    uint32_t ul; /* the underline's own colour (SGR 58), 0 = fg. ABI 17: cells travel as
                    an array, so this append moved the stride. */
} KuiCell;
enum {
    KUI_CELL_BOLD = 1u << 0,
    KUI_CELL_ITALIC = 1u << 1,
    KUI_CELL_UNDERLINE = 1u << 2,
    KUI_CELL_STRIKETHROUGH = 1u << 3,
    KUI_CELL_WIDE = 1u << 4, /* the glyph spans this cell and the next, left blank */
    KUI_CELL_WAVY = 1u << 5, /* the underline is a wave (SGR 4:3); implies it */
    KUI_CELL_DOTTED = 1u << 6, /* the underline is dotted (SGR 4:4); implies it */
};
/* kui_cells cursor_shape: 0 = none. */
enum { KUI_CELL_CURSOR_BLOCK = 1, KUI_CELL_CURSOR_BAR = 2, KUI_CELL_CURSOR_UNDERLINE = 3 };

/* -- Context menus ----------------
 *
 * A menu is a list of items and a point, not a node: the core holds the one
 * a window has open and draws it, so a host asks for one with a call the
 * way it asks for focus, and hears what was chosen as an ordinary event.
 * A right-click the host does not claim with `on_context_menu` opens the
 * stock menu by itself where there is anything standard to offer - an
 * editor, or a `selectable` scope - so this is for the menus a host wants
 * of its own. */

/* KuiMenuItem.role. A standard role means the core does what it can with
 * the row: KUI_MENU_SELECT_ALL it performs, the clipboard three it turns
 * into a KuiMenuAction, and a KUI_MENU_LOOK_UP is the host's panel to show.
 * KUI_MENU_CUSTOM is an item only the host can carry out. The application
 * menu's five (ABOUT through QUIT) are a Mac's own items where macOS draws
 * the bar - the About panel, hide:, hideOtherApplications:,
 * unhideAllApplications:, terminate: - and post nothing; in a menu the core
 * draws, HIDE, HIDE_OTHERS and SHOW_ALL are not offered and ABOUT and QUIT
 * post their event for the host. Appended values, so no ABI bump. */
enum {
    KUI_MENU_CUSTOM = 0,
    KUI_MENU_SEPARATOR = 1,
    KUI_MENU_CUT = 2,
    KUI_MENU_COPY = 3,
    KUI_MENU_PASTE = 4,
    KUI_MENU_SELECT_ALL = 5,
    KUI_MENU_LOOK_UP = 6,
    KUI_MENU_ABOUT = 7,
    KUI_MENU_HIDE = 8,
    KUI_MENU_HIDE_OTHERS = 9,
    KUI_MENU_SHOW_ALL = 10,
    KUI_MENU_QUIT = 11,
};

/* [in] One row of a menu. `label` may be empty for a standard role, which
 * then reads the way this library words it. `id` is what the row posts when
 * chosen (NULL posts its text); `accel` is drawn right-aligned and bound to
 * nothing - the shortcut is the host's, and this only says which one.
 * `enabled` zero draws the row dimmed and inert, which is what a menu does
 * with an impossible item: the row stays where it is rather than vanishing
 * and moving every row under it. */
typedef struct KuiMenuItem {
    KuiStr label;
    uint32_t role;
    uint32_t enabled;
    const KuiValue *id;
    KuiStr accel;
    /* Non-zero draws a checkmark beside the row, and sets the platform's
     * own check state where the host renders the menu: a setting the row
     * *is* (View > Show Sidebar), not a command it runs. */
    uint32_t checked;
    /* Non-zero: the row *is* its accel. Chosen - by the pointer, or by the
     * key equivalent macOS binds - it plays that chord where the keyboard
     * is, as the standard Edit menu's rows do: the press to the key sink,
     * a focused field's undo, copy or caret through the code its key
     * takes. It posts no menu event. A row whose accel does not parse is
     * an ordinary row. ABI 30. */
    uint32_t replay;
    /* A submenu: `submenu_count` rows this row opens, in the same struct,
     * nested as deep as a menu needs ("Sort by" > Name, Date; "Move to" >
     * every folder). The row is drawn with a chevron and opens them beside
     * it - hover, click, Enter or Right - and is never chosen itself; a
     * row inside posts menu:{role, item} like any other, its `id` or its
     * text. In the context menu (kui_open_menu), the select
     * (kui_select) and the menu bar (kui_menu_bar) alike, and as NSMenu
     * submenus where macOS draws the bar. Read while the call runs, as
     * the rows are. Nested past 32 levels - a row that is its own
     * ancestor - the call refuses it, as it refuses a role this build does
     * not know. NULL / 0 (the zeroed row): an ordinary row. ABI 26. */
    const struct KuiMenuItem *submenu;
    size_t submenu_count;
} KuiMenuItem;

/* -- The application menu bar ---------------------------------------------
 *
 * The bar is the same rows
 * one level up: kui_menu_bar_declare takes a list of menus, each a label
 * and the KuiMenuItems above, and the declaration is sticky and diffed the
 * way kui_window_title is. Where the platform owns a menu bar the host
 * hands it over; everywhere else kui_menu_bar draws it into the frame.
 * Either way a chosen row arrives as the message kui_menu_bar_with
 * declared, with menu:{role, item} in it - the field a context menu's
 * choice carries - and as nothing from a bar that declared none. */

/* [in] One menu of the bar. `items` is `count` rows; `enabled` zero dims
 * the whole menu and opens nothing. On macOS the first menu is the
 * application menu, which the OS titles with the app's own name whatever
 * `label` says. */
typedef struct KuiMenu {
    KuiStr label;
    const KuiMenuItem *items;
    size_t count;
    uint32_t enabled;
} KuiMenu;

/* KuiMenu item flags, as kui_menu_bar_item and kui_menu_item report them.
 * SUBMENU marks a row that opens rows of its own: read them by path
 * (kui_menu_item_path, kui_menu_bar_item_path), and report one chosen with
 * kui_activate_menu_path / kui_activate_menu_bar_path. */
enum {
    KUI_MENU_ITEM_ENABLED = 1u << 0,
    KUI_MENU_ITEM_CHECKED = 1u << 1,
    KUI_MENU_ITEM_SUBMENU = 1u << 2,
    KUI_MENU_ITEM_REPLAY = 1u << 3,
};

/* KuiMenuAction.kind. LOOK_UP carries the text to show a definition panel
 * for, and only ever reaches a host that said it can show one. */
enum {
    KUI_MENU_ACTION_SET_CLIPBOARD = 0,
    KUI_MENU_ACTION_PASTE = 1,
    KUI_MENU_ACTION_LOOK_UP = 2,
    /* A secret for the clipboard (kui_set_clipboard_secret): write `text`
     * marked concealed and transient, the way a password manager does -
     * on macOS the pasteboard types org.nspasteboard.ConcealedType and
     * org.nspasteboard.TransientType declared beside the string, on
     * Windows the formats ExcludeClipboardContentFromMonitorProcessing and
     * CanIncludeInClipboardHistory = 0, on KDE x-kde-passwordManagerHint:
     * secret. A host that does not know this kind drops the copy, which
     * for a secret is the safe way to fail. */
    KUI_MENU_ACTION_SET_CLIPBOARD_SECRET = 3,
    /* A picture for the clipboard (kui_set_clipboard_image,
     * kui_capture_to_clipboard): `width` x `height` straight RGBA at
     * `rgba`, borrowed until the next kui_take_menu_action. Put it on the
     * clipboard as the platform's image type; a host that cannot drops
     * it. ABI 37. */
    KUI_MENU_ACTION_SET_CLIPBOARD_IMAGE = 4,
    /* The file at `text` to show in the system's file manager - the
     * devtools' "open folder" under a file the Perf tab saved. Apply it
     * with kui_show_in_folder; a host that cannot drops it. */
    KUI_MENU_ACTION_SHOW_IN_FOLDER = 5,
    /* Files for the clipboard, their paths in `text` a line each, to
     * write as the platform's file list - what a file manager's Copy
     * puts there (kui_set_clipboard_files); a host that cannot drops it. */
    KUI_MENU_ACTION_SET_CLIPBOARD_FILES = 6,
    /* The recording at `text` to open in kui-perf, the trace inspector -
     * the devtools' "open in kui-perf" once the Perf tab saved it. Apply it
     * with kui_open_recording, and show the file in its folder when that
     * fails; a host that cannot drops it. */
    KUI_MENU_ACTION_OPEN_RECORDING = 7,
};

/* kui_input_paste's markers: what the pasteboard said about the text a
 * paste brought back, read from the same types and formats
 * KUI_MENU_ACTION_SET_CLIPBOARD_SECRET writes. */
enum {
    KUI_PASTE_CONCEALED = 1u << 0,
    KUI_PASTE_TRANSIENT = 1u << 1,
};

/* [out] What choosing a row left for the host: the clipboard, which is the
 * host's in this library. SET_CLIPBOARD carries the text to put there - the
 * core worked out *what*, which is the half only it can do - and PASTE asks
 * for what is there, which the host delivers back with kui_input_commit: a
 * focused editor takes it as typing, a focused on_key sink hears it as a
 * "text" event, text:{text, pasted:true} in its on_key message. */
typedef struct KuiMenuAction {
    uint32_t size; /* = sizeof(KuiMenuAction) in, bytes filled out */
    uint32_t kind;
    KuiStr text; /* borrowed until the next kui_take_menu_action */
    /* The same selection with the formatting this library knows about -
     * bold, italic, a span's declared colour. Empty when there is none,
     * and never a replacement for `text`: a clipboard whose only flavour
     * is HTML pastes markup into every plain-text field on the machine.
     * Borrowed like `text`. */
    KuiStr html;
    /* KUI_MENU_ACTION_LOOK_UP only: where to anchor the panel - the
     * baseline origin of the selection's first line, logical viewport px.
     * Zero for every other kind. */
    float x;
    float y;
    /* KUI_MENU_ACTION_SET_CLIPBOARD_IMAGE only: the picture, `width` x
     * `height` straight RGBA, four bytes a pixel, row by row from the top
     * left, borrowed until the next kui_take_menu_action. Zero and NULL
     * for every other kind. ABI 37. */
    uint32_t width;
    uint32_t height;
    const uint8_t *rgba;
} KuiMenuAction;
#define KUI_MENU_ACTION_INIT ((KuiMenuAction){ .size = sizeof(KuiMenuAction) })

/* [out] Where a point landed in the text a keyed node drew (kui_text_hit):
 * a byte offset into that text - across the node's text runs in order, the
 * way the access tree reads a `line`, a `role="none"` subtree skipped - and
 * the visual row within that node, counted across every run the key covers
 * by where the rows sit (a row of inline runs is one row, a wrapped run as
 * many as it wrapped to; not the ordinal `line` node a pointer event's
 * `line` names). */
typedef struct KuiTextHit {
    uint32_t size; /* = sizeof(KuiTextHit) in, bytes filled out */
    uint32_t line;
    uint64_t byte;
} KuiTextHit;
#define KUI_TEXT_HIT_INIT ((KuiTextHit){ .size = sizeof(KuiTextHit) })

/* [out] A caret rect (kui_caret_rect): logical px in viewport coordinates,
 * zero wide, one line tall; from the text's own top-left for
 * kui_caret_in_text and kui_caret_in_rich_text. */
typedef struct KuiCaretRect {
    uint32_t size; /* = sizeof(KuiCaretRect) in, bytes filled out */
    float x, y, w, h;
} KuiCaretRect;
#define KUI_CARET_RECT_INIT ((KuiCaretRect){ .size = sizeof(KuiCaretRect) })

/* [out] What the last layout resolved for a scroll container
 * (kui_scroll_geometry): its box, its content size and the clamped offset,
 * logical px in viewport coordinates. */
typedef struct KuiScrollGeometry {
    uint32_t size; /* = sizeof(KuiScrollGeometry) in, bytes filled out */
    float x, y, w, h;
    float content_w, content_h;
    /* Where it is scrolled to, always a position within the content: the
     * retained offset clamped to the travel below. */
    float offset_x, offset_y;
    /* How far it can travel; zero on an axis that does not scroll. */
    float max_offset_x, max_offset_y;
} KuiScrollGeometry;
#define KUI_SCROLL_GEOMETRY_INIT ((KuiScrollGeometry){ .size = sizeof(KuiScrollGeometry) })

/* [out[]] A silent misconfiguration the core noticed (kui_take_warnings). `code`
 * is stable — "grow-weight-ignored", "transition-auto-key",
 * "duplicate-key" — `key` the node it is about, `message` for people.
 * Strings are borrowed until the next kui_take_warnings on the context. */
typedef struct KuiWarning {
    KuiStr code;
    uint64_t key;
    KuiStr message;
} KuiWarning;

/* -- Audio ----------------------------------------------------------------
 * Sounds are resources, playback is commands: kui_run plays them through
 * the bundled device; a host with its own loop drains
 * kui_take_audio_commands and reports finished playbacks with
 * kui_audio_ended. Volumes are linear amplitude (0..1), durations ms. */

/* [in] Options for kui_play. NULL = defaults; a struct is read literally, so start
 * from KUI_PLAY_INIT (volume 1) rather than zero. */
typedef struct KuiPlay {
    float volume;
    uint32_t looped;
    float fade_in_ms;
} KuiPlay;
#define KUI_PLAY_INIT ((KuiPlay){ .volume = 1.0f })

/* [in] What a kui_audio node declares; read literally (start from KUI_AUDIO_INIT). */
typedef struct KuiAudio {
    uint64_t src;    /* a registered sound */
    float volume;
    uint32_t looped;
    uint32_t paused; /* holds the playback; resumes when cleared */
    uint32_t finish; /* removal releases the playback to play out, rather
                        than stopping it; a loop still stops */
} KuiAudio;
#define KUI_AUDIO_INIT(id) ((KuiAudio){ .src = (id), .volume = 1.0f })

/* Audio command kinds (KuiAudioCommand.kind). */
enum {
    KUI_AUDIO_PLAY = 1,          /* playback, sound, volume, ms = fade-in, looped */
    KUI_AUDIO_STOP = 2,          /* playback, ms = fade-out */
    KUI_AUDIO_SET_VOLUME = 3,    /* playback, volume, ms = tween */
    KUI_AUDIO_PAUSE = 4,         /* playback, ms = fade-out */
    KUI_AUDIO_RESUME = 5,        /* playback, ms = fade-in */
    KUI_AUDIO_MASTER_VOLUME = 6, /* volume, ms = tween */
    KUI_AUDIO_UNLOAD = 7,        /* sound: drop any decoded copy */
};
/* [out[]] One queued command (kui_take_audio_commands). */
typedef struct KuiAudioCommand {
    uint32_t kind;
    uint64_t playback;
    uint64_t sound;
    float volume;
    float ms;
    uint32_t looped;
} KuiAudioCommand;

/* [in] Zero-initialized KuiTextStyle picks defaults (16px, default foreground). */
typedef struct KuiTextStyle {
    float size;
    float line_height; /* <= 0: default (size * 1.35) */
    uint32_t color;    /* 0: default foreground */
    uint32_t family;   /* KUI_FONT_* ; 0 = sans */
    uint64_t font;     /* registered font handle (kui_font_add*); non-zero overrides family */
    uint32_t wrap;     /* KUI_WRAP_* ; 0 = between words */
    uint32_t max_lines; /* at most this many lines; 0 = unlimited */
    uint32_t ellipsis; /* non-zero: end the last line with "..." when cut off (one line unless max_lines) */
    KuiStr features;   /* OpenType features, "tag=value ..." (bare tag = 1, -tag = 0), e.g.
                          "liga=0 calt=0" to keep a coding font's ligatures apart; zeroed =
                          the font's defaults. Appended without a bump, under the [in] rule as
                          it then stood (see the ABI block). */
    uint32_t decoration; /* KUI_DECO_* : underline / strikethrough over every glyph, paint only.
                            Appended without a bump, the same way. */
    uint32_t underline_color; /* 0xRRGGBBAA, the underline's own; 0 = the text's. Non-zero implies
                                 KUI_DECO_UNDERLINE. ABI 17. */
    uint32_t underline_style; /* KUI_UNDERLINE_* ; non-solid implies KUI_DECO_UNDERLINE. ABI 17. */
    uint32_t bold; /* non-zero: the family's bold, as KUI_SPAN_BOLD on a span. ABI 29. */
    uint32_t initial_letter; /* the first letter as a drop cap this many lines tall; 0 or 1 =
                                none, as with max_lines or ellipsis. ABI 31. */
} KuiTextStyle;

/* [in] One run of a rich-text paragraph. */
typedef struct KuiSpan {
    KuiStr text;
    uint32_t color; /* 0: inherit paragraph color */
    uint32_t flags; /* KUI_SPAN_* */
    uint32_t bg;    /* 0xRRGGBBAA behind the span's glyphs alone, one rect per line it
                       covers, so it follows the span across a wrap; 0 = none. ABI 8:
                       spans travel as an array, so this append moved the stride. */
    uint32_t underline_color; /* the underline's own, 0 = the span's; non-zero implies
                                 KUI_SPAN_UNDERLINE. ABI 17. */
    uint32_t underline_style; /* KUI_UNDERLINE_* ; non-solid implies KUI_SPAN_UNDERLINE. ABI 17. */
    float bg_radius; /* bg's corner radius, logical px; 0 = square. Above zero, bg is joined
                        into one shape with every rounded background of the same colour and
                        radius it meets - on the line above or below, or end to end on its
                        own line, in this text or another: convex where a line reaches past
                        its neighbour, a fillet where it falls short, round where nothing
                        meets it. A selection over rows is one outline. ABI 20. */
    uint32_t family; /* with KUI_SPAN_FAMILY in flags, the span's own face, a KUI_FONT_*:
                        inline code in KUI_FONT_MONO inside a sans line; without it, the
                        paragraph's (a zeroed span). ABI 26. */
    float size;      /* the span's own size, logical px; its line height scales with it at
                        the paragraph's ratio, and a line is as tall as its tallest span.
                        0 = the paragraph's. ABI 26. */
    uint64_t font;   /* a registered font handle (kui_font_add*), the span's face; non-zero
                        overrides family, as KuiTextStyle.font does. ABI 26. */
    float bg_pad;    /* how far bg reaches past the span's first and last glyphs, logical
                        px, at the two ends of the rect it is drawn in and on each line
                        a wrapped span covers; never between spans of one bg, nor over
                        another background it meets (the shared edge stays; two closer
                        than their padding share the gap). Paint only: layout and hits
                        do not move. 0 = none. ABI 40: spans travel as an array, so this
                        append moved the stride (64 bytes on 64-bit, from 56). */
} KuiSpan;

/* The window an app starts in - the one kui_run opens - which is always
 * live and is named "main". Other windows get the id their KUI_CMD_OPEN
 * carried. */
#define KUI_WINDOW_MAIN 0u

/* What kind of surface a declared window is (KuiWindowConfig.kind).
 * KUI_WINDOW_KIND_POPUP is a menu surface: borderless, off the taskbar,
 * owned by the window that declared it and closed when that window closes,
 * placed against KuiWindowConfig.anchor_* in screen coordinates rather than
 * clamped into a viewport, and non-activating - it must not take OS focus,
 * or opening a combobox would blur the field that opened it, so while it is
 * up you route the owner's keys to it and leave the owner's env `focused`
 * true. Reach for it only for the placements an in-window float cannot
 * make: a list taller than the window, a menu near an edge with nowhere
 * in-window to go, a panel beside the app.
 *
 * KUI_WINDOW_KIND_SURFACE is an island you draw (ADR 0076,
 * docs/adr/0076-an-island-is-a-window-the-host-draws.md): never an OS
 * window. On its KUI_CMD_OPEN, make a context for it with
 * kui_ctx_new_in(main) and kui_env_set_window(that, cmd.window, ...), build
 * the view into it each turn at cmd.config's size and a scale of your own
 * (your texture's pixels per logical px), draw its draw data into your
 * texture (kui.h's "Drawing it yourself") and map that into your world.
 * Its size follows its declaration every frame: a change arrives as
 * KUI_CMD_SET_SIZE. Feed it input in its own logical px once you have
 * un-projected the pointer onto it, kui_input_cursor_left when the ray
 * misses. Send keys to the context the last press landed in. For controls
 * mirrored in the HUD (see kui_access_attach), the main context handles
 * input, including keys. Do not forward a second press to the island.
 * It closes with the declaring window. kui_run opens nothing for one and
 * warns surface-without-host.
 *
 * Any other value opens a normal window - so a host built against a later
 * header degrades to a window rather than to nothing - and raises the
 * unknown-window-kind warning saying so. */
#define KUI_WINDOW_KIND_NORMAL 0u
#define KUI_WINDOW_KIND_POPUP 1u
#define KUI_WINDOW_KIND_SURFACE 2u

/* Why a window was asked to go away (kui_window_dismissed). */
#define KUI_DISMISS_OUTSIDE 0u
#define KUI_DISMISS_ESCAPE 1u

/* [in] What a declared window is (kui_window_declare), and what a
 * KUI_CMD_OPEN carries back out. Read literally, so start from
 * KUI_WINDOW_CONFIG_INIT - a normal, activating 640x480 window -
 * KUI_WINDOW_POPUP_INIT for a non-activating popup, or pass NULL for
 * exactly the first. A zero width or height means the default. */
typedef struct KuiWindowConfig {
    uint32_t kind;      /* KUI_WINDOW_KIND_*; anything else warns and opens normal */
    float width, height; /* initial inner size, logical px */
    uint32_t activates; /* whether opening it takes OS focus */
    /* KUI_WINDOW_KIND_POPUP only: what the popup is placed against, in the
     * declaring window's own logical coordinates - which is exactly the
     * rect an onLayout event reports for the field the menu belongs to, so
     * you need no new geometry query. Resolve it to screen coordinates
     * against that window's position. */
    float anchor_x, anchor_y, anchor_w, anchor_h;
} KuiWindowConfig;
#define KUI_WINDOW_CONFIG_INIT \
    ((KuiWindowConfig){ .kind = KUI_WINDOW_KIND_NORMAL, .width = 640, .height = 480, .activates = 1 })
#define KUI_WINDOW_POPUP_INIT \
    ((KuiWindowConfig){ .kind = KUI_WINDOW_KIND_POPUP, .activates = 0 })

/* [in] The messages the events about a window arrive as (kui_root_with,
 * ADR 0048): its root's windowEvents group. Each is borrowed while the
 * call runs, like a KuiSpec's messages, and NULL - the zeroed struct - is
 * an event the window does not hear: no handler, no event. Each arrives
 * with the event's data under the field named for it, as a node's do.
 * env still reads every fact they report, declared or not. ABI 33.
 *
 *     KuiValue *resized = kui_value_map();
 *     kui_value_map_set(resized, KUI_STR("kind"), kui_value_str(KUI_STR("resized")));
 *     KuiWindowEvents events = { .on_resize = resized };
 *     kui_root_with(ctx, &root, &events);
 *     kui_value_free(resized);
 */
typedef struct KuiWindowEvents {
    /* resize:{width, height, scale}: the viewport or the scale moved. */
    const KuiValue *on_resize;
    /* window:{phase:"focused"|"blurred"}: this window gained or lost the
     * keyboard. Its opening and closing are its declaration's
     * (kui_window_declare_with). */
    const KuiValue *on_focus;
    /* system:{appearance, accent, motion, locale, assistive}: a setting
     * the user changed in the OS, env's system facts as they now read. A
     * host that retains its view and follows the OS's dark mode declares
     * this, since nothing else re-runs it. */
    const KuiValue *on_system_settings_change;
    /* The system's fonts changed: the message as declared, no data. */
    const KuiValue *on_fonts;
    /* modifiers:{shift, ctrl, alt, super}: the held modifiers changed. */
    const KuiValue *on_modifiers;
    /* open:{paths}: the OS asked the app to open documents
     * (kui_input_open). Read on the main window's root alone: the OS
     * opens documents to the app, not to one of its windows. */
    const KuiValue *on_open;
} KuiWindowEvents;

/* [out] One window command (kui_take_window_command): what a chrome node
 * asked for, or what the declared window set decided. Plain data - an open
 * carries no title; the window's first frame declares one through
 * kui_window_title - so nothing borrowed enters your drain loop. */
typedef struct KuiWindowCommand {
    uint32_t size;   /* = sizeof(KuiWindowCommand) in, bytes filled out */
    uint32_t kind;   /* KUI_CMD_* */
    uint32_t window; /* which window; for KUI_CMD_OPEN the new window's id */
    uint16_t origin; /* KUI_CMD_OPEN: whose declaration won (0 = you, 1+ = an extension) */
    KuiWindowConfig config; /* KUI_CMD_OPEN only */
    float width, height;    /* KUI_CMD_SET_SIZE only: the size asked for, logical px */
    uint32_t owner;         /* KUI_CMD_OPEN: the window whose frame declared this one -
                             * a popup's owner, whose position its anchor is measured
                             * against and whose closing closes it (the core queues
                             * that KUI_CMD_CLOSE for you) */
} KuiWindowCommand;
#define KUI_WINDOW_COMMAND_INIT ((KuiWindowCommand){ .size = sizeof(KuiWindowCommand) })

/* [out] One polled event. `size` leads it so that a field appended later
 * reaches a host that has not recompiled as a shorter write, not a longer
 * one - `window` is the first field that actually did (ABI 4). A host built
 * against ABI 3 reserves through `payload`, which is still the ABI-1 floor,
 * so it keeps polling correctly and simply never sees `window`. */
typedef struct KuiEvent {
    uint32_t size;           /* = sizeof(KuiEvent) in, bytes filled out */
    uint16_t origin;         /* which frontend drew the node: 0 = you, 1+ = extensions */
    uint64_t key;
    const KuiValue *payload; /* borrowed; may be NULL */
    uint32_t window;         /* which window it came from: the KuiCtx's kui_env_set_window id */
    /* Where kui_emit sends an answer to this event (ABI 10). NULL on every
     * event you polled yourself; set only on the one an extension's
     * kui_ext_on_event is handed, and only for that call. Not yours to
     * read or write - pass the event back to kui_emit and it is used for
     * you. See KuiReplySink. */
    KuiReplySink *reply_sink;
    /* The key of the component instance whose fill drew the node - what
     * kui_key_of answers for the `key` prop it was placed with - or 0 for a
     * node you drew yourself. One extension is placed many times, so
     * `origin` cannot say which; this routes an event by the instance it
     * came from. Called `slot` before ABI 39 (ADR 0067); same place. */
    uint64_t instance;
    /* What happened (ABI 33): the event's kind - "click", "drag", "key",
     * "change", "submit", "resize", ... (docs/props.md lists them). The
     * payload no longer says it: every payload is the message its handler
     * declared, the event's data in the one field named for this kind
     * (`drag` on a drag, `resize` on a resize). A node's handlers are its
     * KuiSpec's; the window's own events' are its root's KuiWindowEvents
     * (kui_root_with), a declared window's opening, closing and dismissal
     * its kui_window_declare_with's, and the menu bar's choice its
     * kui_menu_bar_with's. Static: valid for the library's life, never
     * freed. Empty on a host reserving an older layout. */
    KuiStr event;
    /* Who raised it (ABI 39, ADR 0067): the namespace of the extension
     * whose instance emitted a component event - the one kui_slot placed,
     * say, so a host that hears one message from many contributors can
     * tell them apart - and empty for anything else. The message stays
     * yours; this rides beside it. Borrowed like the payload: until the
     * next kui_poll_event or kui_ctx_free, or for the callback it is
     * handed to. Empty on a host reserving an older layout. */
    KuiStr from;
} KuiEvent;
#define KUI_EVENT_INIT ((KuiEvent){ .size = sizeof(KuiEvent) })

/* [lib] One quad of the display list, read through KuiDrawData.quads. You
 * stride the array with your own sizeof, so its layout is pinned by
 * KUI_ABI_VERSION rather than by anything in-band. */
typedef struct KuiQuad {
    float x, y, w, h;        /* physical pixels */
    float color[4];
    float border_color[4];
    float radius[4];         /* corner radii, clockwise from the top-left */
    float border_w;
    /* KUI_QUAD_SHADOW: blur radius, also how far the rect is inflated.
     * KUI_QUAD_GLYPH_MASK and KUI_QUAD_TEXTURE: the quad's turn in radians,
     * clockwise, about the rect's centre - 0 on every glyph and image, and
     * on a path's quads the path's `rotate`. Turn the four corners; sample
     * the texels linearly. A renderer that ignores it draws turned paths
     * upright (docs/adr/0041-a-mask-turns-about-its-centre.md). */
    float blur;
    uint32_t kind;           /* KUI_QUAD_* */
    /* Which entry of KuiDrawData.clips clips this quad. An index and not
     * the clip itself since ABI 11: a clip is 32 bytes and a frame has a
     * handful of them, so carrying one per quad was paid by every quad of
     * every frame for a value nearly all of them share. Read
     * dd.clips[q.clip]; entry 0 clips nothing, so there is no null case. */
    uint32_t clip;
    uint32_t uv[4];          /* atlas texels: x, y, w, h; KUI_QUAD_SEGMENT: the endpoints as float bits */
} KuiQuad;

/* [lib] One clip the frame's quads name, read through KuiDrawData.clips.
 * You stride the array with your own sizeof, as with KuiQuad. */
typedef struct KuiClip {
    float rect[4];           /* physical px: pixels outside are transparent */
    /* Corner radii (physical px), clockwise from the top-left: pixels
     * outside the ROUNDED clip are transparent too. A clipping node with a
     * radius rounds what it clips, the way CSS rounds `overflow: hidden`
     * under a `border-radius`. All zero - every clip of a frame with no
     * rounded clipper - is the plain rect clip, so a renderer that ignores
     * this field is correct until an app rounds one. */
    float radius[4];
    /* The turn every quad naming this entry is drawn through (ADR 0043):
     * angle in radians (clockwise, y down), scale, tx, ty - a pixel of
     * the quad's own rect at p lands at R(angle) * scale * p + (tx, ty).
     * {0, 1, 0, 0}, the identity, on every entry of a frame that turns
     * nothing, so a renderer that ignores it draws a turned subtree
     * upright and is otherwise correct. Turn the four corners, keep
     * everything the fragment stage reads in the quad's own space; the
     * shader in crates/kui-wgpu/src/shader.wgsl is the reference. ABI
     * 27. */
    float transform[4];
    /* The stretch before the turn (scaleX / scaleY, backlog C149): sx, sy,
     * shear - a pixel of the quad's own rect at p is first taken to
     * (sx * p.x + shear * p.y, sy * p.y), then through transform. {1, 1,
     * 0} on every entry that stretches nothing, so a renderer that ignores
     * it draws a stretched subtree unstretched. A shear is never declared:
     * it is what a turn inside a stretch composes to. ABI 41. */
    float stretch[3];
    /* A second clip in the quad's own space, before the turn: x, y, w, h
     * (physical px), from clipping nodes inside a turned subtree - test
     * it against the pixel's position before the turn. A rect past any
     * pixel when nothing inside a turn clips, and on every entry of a
     * frame with no turn. ABI 27. */
    float inner[4];
    /* inner's corner radii, as radius is rect's. */
    float inner_radius[4];
} KuiClip;

/* Where a KuiFragmentDraw's `image` is: none, the atlas, or a
 * texture of its own named by `image_texture`. */
enum { KUI_FRAGMENT_IMAGE_NONE = 0, KUI_FRAGMENT_IMAGE_ATLAS = 1,
       KUI_FRAGMENT_IMAGE_TEXTURE = 2 };

/* [out-array] One KUI_QUAD_FRAGMENT's draw, addressed by that quad's uv[0].
 * `params` is what the node declared, zero-padded to sixteen; the shader
 * reads them as four vec4<f32>. `fragment` is the handle, for
 * kui_fragment_source and for keying a pipeline cache. `image_source` says
 * where the draw's image (kui_fragment_with) is: KUI_FRAGMENT_IMAGE_NONE,
 * _ATLAS - bind the atlas at group 0, as for any fragment - or _TEXTURE -
 * bind the texture `textures[image_texture]` names in the atlas's place,
 * exactly as a KUI_QUAD_TEXTURE quad asks. `image_uv` is the texel rect
 * the shader is given as FragmentIn::image, in whichever is bound; zero
 * with none. The three were appended in ABI 15. */
typedef struct KuiFragmentDraw {
    uint64_t fragment;
    float params[16];
    uint32_t image_source;
    uint32_t image_texture;
    uint32_t image_uv[4];
} KuiFragmentDraw;

/* [out-array] One KUI_QUAD_TEXTURE's draw, addressed by that quad's uv[0].
 * `image` is the handle, for kui_image_pixels and for keying a texture
 * cache; `rev` moves with every kui_image_update, so a renderer that
 * uploaded this revision has nothing to do; `width`/`height` are the
 * pixels' size; `uv` is the texel rect to show - the whole image, or the
 * crop a KUI_FIT_COVER made. Added in ABI 14. */
typedef struct KuiTextureDraw {
    uint64_t image;
    uint32_t rev;
    uint32_t width, height;
    uint32_t uv[4];
} KuiTextureDraw;

/* [out] Everything a renderer needs for the finished frame. */
typedef struct KuiDrawData {
    uint32_t size;                /* = sizeof(KuiDrawData) in, bytes filled out */
    const KuiQuad *quads;
    size_t quad_count;
    float viewport_w, viewport_h; /* physical pixels */
    float scale;
    const uint8_t *atlas_pixels;  /* RGBA, atlas_size^2 * 4 bytes */
    uint32_t atlas_size;          /* either way between frames: size the
                                   * texture to it, not to the largest seen */
    bool atlas_dirty;             /* re-upload when set or epoch changed;
                                   * atlas_dirty_rect says which part */
    uint64_t atlas_epoch;         /* never 0: a zeroed "epoch I uploaded"
                                   * differs from the first page's, so the
                                   * first upload is whole */
    /* One per KUI_QUAD_FRAGMENT quad, indexed by its uv[0]; NULL and 0 on a
     * frame that draws none. Added in ABI 9. */
    const KuiFragmentDraw *fragments;
    size_t fragment_count;
    /* The frame clock in seconds, for a fragment's `time`. */
    float time;
    /* The clips quads index through KuiQuad.clip. Never empty on a frame
     * that drew anything: entry 0 clips nothing. Added in ABI 11. */
    const KuiClip *clips;
    size_t clip_count;
    /* One per KUI_QUAD_TEXTURE quad, indexed by its uv[0]; NULL and 0 on a
     * frame that draws none. Added in ABI 14. */
    const KuiTextureDraw *textures;
    size_t texture_count;
    /* What of the atlas changed since the last kui_draw_data, x, y, w, h in
     * texels. With atlas_dirty set and atlas_epoch what you uploaded last,
     * upload this rect alone: the rows are atlas_pixels' own, so the source
     * starts at (y * atlas_size + x) * 4 with a stride of atlas_size * 4. A
     * new glyph is its own few texels, not the 4 MB page. When the epoch
     * moved it is the whole page; zero with atlas_dirty clear. Added in
     * ABI 40 (backlog F228). */
    uint32_t atlas_dirty_rect[4];
    /* Where the frame drew, x, y, w, h in whole physical px inside the
     * viewport: the union of every quad's footprint (a shadow's blur, a
     * stroke's width, a turned node where it is drawn), cut by its clip.
     * Scissor the clear, the draw and the composite to it, so a
     * full-window overlay that drew two tags pays for two tags. Zero on a
     * frame that drew nothing. Added in ABI 42 (backlog F235). */
    uint32_t bounds[4];
} KuiDrawData;
#define KUI_DRAW_DATA_INIT ((KuiDrawData){ .size = sizeof(KuiDrawData) })

/* -- Drawing it yourself ---------------------------------------------------
 *
 * A host with its own GPU device draws KuiDrawData with kui's own shader
 * and instance packing, so a release that moves either moves every
 * renderer with it (backlog F234; kui-wgpu draws through the same):
 *
 *   - kui_renderer_wgsl(KUI_WGSL_SINGLE or _DUAL): the WGSL, entry points
 *     vs_main and fs_main. Group 0: binding 0 a uniform of eight floats -
 *     viewport w, h (physical px, the draw data's), atlas size twice, the
 *     frame clock, the scale, two of padding; binding 1 the atlas texture
 *     (RGBA8, atlas_pixels; atlas_dirty_rect says what to upload); 2 a
 *     linear sampler; 3 a nearest one, both clamped to the edge. Blend:
 *     the SINGLE variant writes straight colour with its coverage as alpha
 *     - colour src SrcAlpha, dst OneMinusSrcAlpha; alpha src One, dst
 *     OneMinusSrcAlpha - and the DUAL one premultiplied colour with a
 *     per-channel coverage - colour src One, dst OneMinusSrc1; alpha src
 *     One, dst OneMinusSrc1Alpha. Into an Unorm target (RGBA8Unorm,
 *     BGRA8Unorm): the colours are kui's as written, no sRGB encode.
 *   - kui_instance_stride() and kui_instance_attributes(): the vertex
 *     buffer's layout, stepped per instance - each attribute a float32x2
 *     or float32x4 at its shader location and byte offset. Build the
 *     pipeline from these and a later library's layout needs no change.
 *   - kui_pack_instances(ctx, bytes, len): the finished frame's quads as
 *     those instances. Draw a triangle list, six vertices an instance, in
 *     one pass over a cleared target.
 *
 * What the instances leave out are passes: a backdrop blur (an empty
 * instance), an opacity group's picture (none unless
 * kui_set_opacity_groups), a texture-backed image (KUI_QUAD_TEXTURE: kind 3
 * drawn with that image's texture bound in the atlas's place, a run of its
 * own) and a registered fragment (its own pipeline).
 *
 * On WebGPU all of the above is kui_wgpu.h, beside this header (backlog
 * F263): header-only against webgpu.h, kui_wgpu_init for the pipeline,
 * kui_wgpu_draw into a render pass you began, kui_wgpu_free; it leaves
 * out the same four, drawing nothing where they are. Odin's is the
 * kui/wgpu package. The reference hosts draw through them:
 * examples/c/tools/wgpu_host.c (wgpu-native's C API, offscreen, its
 * pixels checked) and examples/odin/tools/wgpu_host.odin (vendor:wgpu, the
 * same offscreen, and --window on GLFW with kui over a world). */
enum {
    KUI_WGSL_SINGLE = 0,
    KUI_WGSL_DUAL = 1,
};
KuiStr kui_renderer_wgsl(uint32_t variant);
uint32_t kui_instance_stride(void);
uint32_t kui_instance_attributes(uint32_t *out, uint32_t cap);
size_t kui_pack_instances(KuiCtx *ctx, uint8_t *out, size_t len);

/* -- The host loop --------------------------------------------------------
 *
 * A host with its own window (no kui_run) runs one turn per frame, in this
 * order - what kui_run itself does (backlog F229):
 *
 *     1. input   kui_input_* for what the window delivered, in logical px.
 *                Hit-tested against the last finished frame, so a click's
 *                on_click is queued here, before anything is built.
 *     2. drain   while (kui_poll_event(ctx, &ev)) update your model.
 *     3. build   kui_frame_begin, your view, kui_frame_finish.
 *     4. drain   again: what the frame itself raised (below).
 *     5. draw    kui_draw_data, upload the atlas (atlas_dirty_rect), draw.
 *
 * The second drain is for events no input caused, which only a finished
 * frame can raise:
 *  - the root's on_resize, from a kui_frame_begin at a new size;
 *  - on_hover enter / leave, when the new layout put another node under a
 *    pointer that did not move;
 *  - on_layout, a node's rect when it changed (kui_layout_of reads the
 *    same rect back during the next build);
 *  - on_query, a `when` rule's answer (ADR 0069), and on_range, the rows a
 *    list or table now shows;
 *  - on_scroll, where a held drag's autoscroll moves a handler's content;
 *  - answers to what was asked between frames: a capture, a declared
 *    window's on_window, a selection's on_selection_range.
 * They also ride with the next input's events, so a host that skips the
 * second drain hears them a turn late, not never. When the second drain
 * changed your model, build once more before drawing (step 3 again): that
 * frame's cause is KUI_FRAME_CAUSE_AFTER_FRAME, and kui_run does the same.
 * A view that declares none of the handlers above has nothing to drain
 * there.
 *
 * Input from GLFW or SDL3: kui_glfw.h and kui_sdl3.h beside this header
 * (header-only) carry step 1. They map the libraries' keys to kui's names
 * and send them through the right halves (backlog F239). They send the
 * pointer the way kui_run does (backlog F265): clicks counted, the scroll
 * a wheel's lines or a trackpad's points, its gestures begun after a
 * 0.2 s pause, on state the host owns. kui_glfw_install sets every GLFW
 * callback, chained to the host's; kui_sdl3_event forwards every SDL
 * event it knows, including SDL_EVENT_TEXT_EDITING for composition.
 * After each frame call kui_sdl3_set_text_input_area(&input, window)
 * on the main thread to position the candidate list at the caret.
 * Odin has kui/glfw and kui/sdl3.
 *
 * Screen readers: kui_access_attach(ctx, the window's native handle) once,
 * after making the window. On Linux also supply kui_access_window_state
 * and kui_access_set_waker (see the Accessibility section).
 *
 * When to run a turn at all: on input, while kui_owed(ctx) is non-zero
 * (a transition, an autoscroll), and when your model changed. Between
 * those the window can sleep.
 *
 * Skipping the draw: with kui_set_frame_trace(ctx, true), a frame after
 * which kui_frame_unchanged(ctx) is 1 and the draw data's atlas_dirty is
 * clear drew exactly what the one before it drew, so a host that keeps
 * last frame's target (an overlay texture, say) skips its render pass and
 * composites what it has. The trace keeps a digest of every frame, a cost
 * only a host that skips draws needs. When it does draw, the draw data's
 * bounds is where the frame drew: scissor the clear, the draw and the
 * composite to it (backlog F235).
 *
 * The UI over a world of its own (a game, a map, a 3D view): before step
 * 1 hands an input to the world as well, kui_pointer_wants and
 * kui_keyboard_wants say whether it is the UI's (backlog F233), and
 * kui_hit names the node at a point; feed kui every event either way. A
 * transparent root paints nothing, so only what the view paints - and
 * what kui takes the pointer on - blocks the world; KuiSpec.host_hit
 * moves a box either way.
 *
 * Text on a renderer without dual-source blending: subpixel glyphs
 * (KUI_QUAD_GLYPH_SUBPIXEL) need per-channel blending, and are off unless
 * kui_set_subpixel_text(ctx, true) turned them on; leave them off there.
 */

/* -- Context ------------------------------------------------------------- */
KuiCtx *kui_ctx_new(void);
/* A context that joins `other`'s session (backlog F237): the same
 * registered fonts, images and sounds, the same installed families and
 * shaping caches, the same audio device - so a second HUD, or an island
 * drawn into a target of its own, loads and shapes nothing twice. Its
 * tree, focus, scroll, viewport, events and glyph atlas are its own (each
 * context's draw data carries its own atlas). The session lives while any
 * of its contexts does, so free them in any order; they all belong to the
 * thread that made the first. NULL for a NULL `other`. */
KuiCtx *kui_ctx_new_in(KuiCtx *other);
void kui_ctx_free(KuiCtx *ctx);

/* -- Input (logical coordinates) + events -------------------------------- */
void kui_input_cursor(KuiCtx *ctx, float x, float y);
void kui_input_cursor_left(KuiCtx *ctx);
/* clicks: host-counted multi-click for presses (1 single, 2 double = word
 * select, 3 triple = line select); ignored on release. The count picks the
 * grain everywhere text can be selected — an editor, a `selectable` scope,
 * and a `cells` grid, where it counts in cells. This is the primary
 * button; kui_input_mouse_button carries the others. */
void kui_input_mouse(KuiCtx *ctx, bool down, uint32_t clicks);
/* Buttons (kui_input_mouse_button). Only the primary one presses, drags,
 * places the caret and clicks; the secondary one asks the node under it
 * for a context menu (KuiSpec.on_context_menu) and moves nothing else.
 * Every non-primary button reaches a node claiming it with
 * KuiSpec.on_button, which a claimed secondary press is
 * instead of the menu; pass 3 + n for a further button n. */
enum {
    KUI_MOUSE_PRIMARY = 0,
    KUI_MOUSE_SECONDARY = 1,
    KUI_MOUSE_MIDDLE = 2,
    KUI_MOUSE_OTHER = 3,
};
/* The buttons KuiSpec.on_button claims (KuiSpec.buttons), or-ed; none set
 * is all three. KUI_BUTTONS_OTHER is every button past the middle one. */
enum {
    KUI_BUTTONS_SECONDARY = 1,
    KUI_BUTTONS_MIDDLE = 2,
    KUI_BUTTONS_OTHER = 4,
};
/* kui_input_mouse for a named button (KUI_MOUSE_*). */
void kui_input_mouse_button(KuiCtx *ctx, bool down, uint32_t button,
                            uint32_t clicks);
/* A wheel/trackpad delta, a scroll gesture of its own: it goes to the
 * innermost scroller under the pointer that can move that way, one at its
 * limit passing it to the one around it. */
void kui_input_scroll(KuiCtx *ctx, float dx, float dy); /* +y = scroll up */
/* A delta that is part of a scroll gesture: `begins` on its
 * first event; the rest go on to the targets that one picked, wherever the
 * pointer or the content under it has gone since. For a host with its own
 * event loop that can tell one swipe from the next (kui_run's runner
 * begins one after a 200 ms pause). */
void kui_input_scroll_gesture(KuiCtx *ctx, float dx, float dy, bool begins);
/* A wheel's notches, in lines (+y = scroll up), as part of a scroll
 * gesture, latched as kui_input_scroll_gesture is at kui_wheel_feel's
 * line_px a line (48 by default). On a
 * scroll container a whole notch glides toward a target further notches
 * move, rather than jumping (ADR 0050), unless kui_set_smooth_wheel turned
 * that off or the system asks for reduced motion; a fraction of a line is
 * applied as it comes. What kui_run sends for a mouse wheel. */
void kui_input_wheel(KuiCtx *ctx, float lx, float ly, bool begins);
/* A trackpad's pinch, as part of a pinch gesture (backlog F256): delta the
 * magnification since the last event (+ = zoom in), `begins` on its first.
 * The first event picks the innermost on_scroll node around the pointer -
 * whatever its scroll_axes, passing by one that names scroll_mods - and
 * the rest go to it wherever the pointer goes, as its on_scroll message
 * with scroll:{x, y, dx:0, dy:0, lines:null, zoom} in it. Nothing scrolls
 * for it; with no such node it is dropped. What kui_run sends for a macOS
 * trackpad's pinch. */
void kui_input_pinch(KuiCtx *ctx, float delta, bool begins);
void kui_input_text(KuiCtx *ctx, KuiStr text);   /* typing/paste -> focused editor */
/* Text an IME committed at the end of a composition: a focused editor takes
 * it as kui_input_text would; otherwise the focused on_key sink hears a
 * "text" event, its on_key message with text:{text} in it - the one
 * committed text a key event never
 * carries. Typing stays on kui_input_text (a sink already hears it as the
 * key event's text). */
void kui_input_commit(KuiCtx *ctx, KuiStr text);
/* The clipboard's answer to a KUI_MENU_ACTION_PASTE, with the pasteboard's
 * markers as KUI_PASTE_* bits: routed as kui_input_commit
 * is, and the focused on_key sink hears text:{text, pasted: true} in its
 * on_key message, with concealed: true / transient: true for the bits that are set -
 * absent, never false, for those that are not. 0 is a paste nothing
 * marked, the same answer kui_input_commit gives while a paste is asked
 * for; pasted is what tells either answer from an IME's commit. */
void kui_input_paste(KuiCtx *ctx, KuiStr text, uint32_t marks);
/* In-progress IME composition shown at the focused editor's caret, or with
 * no editor focused delivered to the focused on_key sink as
 * preedit:{text, cursor} in its on_key message; empty text clears it, the commit
 * arrives via kui_input_commit. cursor_* are byte offsets into text
 * (UINT32_MAX = none). The candidate window's place is kui_ime_rect either
 * way: a custom editor's `line` carrying `caret` says where. */
void kui_input_preedit(KuiCtx *ctx, KuiStr text, uint32_t cursor_start,
                       uint32_t cursor_end);
void kui_input_key(KuiCtx *ctx, uint32_t key, uint32_t mods); /* KUI_KEY_* + KUI_MOD_* */
/* Raw keys for on_key sinks (the editing keys go through kui_input_key
 * above). `code` is a single character as the layout produced it ("W", "$")
 * or a name ("left", "enter", "escape", "f5", ...); `physical` is the
 * US-QWERTY key at that *position*, spelled the same way, or {NULL, 0} when
 * the host does not track positions (then it is the position's US key: the
 * lower-case letter for a letter, `code` for everything else - the pair a
 * window reports for shift-Z is code "Z", physical "z");
 * `kmods` is
 * KUI_KMOD_* bits, with KUI_KLOCK_*, one KUI_KLOC_* and KUI_KLAYOUT_NONLATIN
 * beside them; `text` is what the press inserts, or {NULL, 0} to derive it from
 * `code`; `repeat` marks an auto-repeat. The focused sink polls a "key"
 * event, its on_key message with key:{phase="down", code, physical, ctrl,
 * alt, shift, super, text, repeat, location, caps_lock, num_lock} in it,
 * for each press; a sink whose KuiSpec set key_up hears the
 * release too, as the same payload with phase="up" and a null `text`. A
 * release whose press the sink never got resolves nothing, and moving focus
 * while a key is held delivers the "up" first, so a held-key binding (WASD,
 * press-and-hold) cannot be left stuck down. An unknown `code` or `physical`
 * is ignored.
 *
 * Passing both is what makes a keymap portable. A layout that produces
 * something outside ASCII (Cyrillic, Greek, Hebrew, Arabic) would leave a
 * Latin keymap matching nothing at all, so kui reports the position's US
 * key as `code` instead, as Shift prints it ("J", ":"; unshifted under
 * Alt), while a {NULL, 0} `text` is still the `code` passed, the layout's
 * own character; `physical` is there either way for a keymap that
 * would rather bind the finger than the label (WASD). A host that knows
 * its layout is not Latin sets KUI_KLAYOUT_NONLATIN, and the US key stands
 * in for the layout's ASCII too - macOS Russian's "]" on the key printed
 * "`" is "`" (F115). A host passing
 * {NULL, 0} gets the default above. */
void kui_input_key_down(KuiCtx *ctx, KuiStr code, KuiStr physical,
                        uint32_t kmods, KuiStr text, bool repeat);
void kui_input_key_up(KuiCtx *ctx, KuiStr code, KuiStr physical,
                      uint32_t kmods);
/* Files dragged in from the OS: `paths` are `count` OS paths, x/y the
 * pointer in logical viewport coordinates. kui_input_drag_files is entering
 * and moving alike - the zone under the point hears drop:{phase:
 * "enter"|"move", ...} in its on_drop message, a zone it left hears "leave", a repeat at the
 * same point is nothing. kui_input_drop_files is the release: the zone
 * there hears phase "drop" and no leave after it; with no zone there,
 * nothing but the lit zone's leave. kui_input_drag_cancel is the files
 * leaving the window or the OS ending the drag elsewhere. The host answers
 * the OS from kui_drop_target after each report: a copy operation over a
 * zone, not-allowed elsewhere, a release off every zone refused. winit's
 * own three file events carry no position; the Rust runner reads it from
 * the platform. */
void kui_input_drag_files(KuiCtx *ctx, const KuiStr *paths, size_t count,
                          float x, float y);
void kui_input_drop_files(KuiCtx *ctx, const KuiStr *paths, size_t count,
                          float x, float y);
void kui_input_drag_cancel(KuiCtx *ctx);
/* The OS asked the app to open `count` documents (`paths`, file-system
 * paths): the Finder's Open With, a file dropped on the Dock icon,
 * `open -a`. They arrive as the main window's on_open message
 * (KuiWindowEvents, kui_root_with) with open:{paths} in it, and as
 * nothing where its root declares none; none emits nothing. A document
 * that arrives before any frame finished (at launch) waits for the first
 * one, so the group it declares hears it. Under kui_run the macOS runner
 * sends it, at launch and while running; a host driving its own window
 * sends it from its app delegate's application:openURLs:. Windows and
 * Linux hand documents over in argv instead. */
void kui_input_open(KuiCtx *ctx, const KuiStr *paths, size_t count);
/* A whole key going down, the way a window sends it - the call a host
 * driving kui from its own event loop wants, and the one a headless test
 * wants. Spelled exactly as kui_input_key_down, and it sends that press
 * first; then it asks the core what that key *means*, which is what
 * kui_input_key carries on its own: Escape dismisses a modal, Tab walks the
 * focus ring, an arrow nudges a focused slider, Space presses a focused
 * control, a printable character reaches the focused editor.
 *
 * The two calls above stay as the halves, for a host that means to drive one
 * channel and not the other. A host that means "the user pressed this key"
 * wants this one: kui_input_key_down(ctx, KUI_STR("escape"), ...) alone
 * leaves a modal open, because it is only half of what a keyboard does. An
 * unknown `code` or `physical` is ignored, as there. */
void kui_input_press(KuiCtx *ctx, KuiStr code, KuiStr physical, uint32_t kmods,
                     KuiStr text, bool repeat);
/* The same key coming up, spelled the way kui_input_press spells it
 * (`physical` included, {NULL, 0} for "same as `code`"). One channel,
 * because only one has a second half: the editing keys act on the way down,
 * so this is kui_input_key_up under the name that pairs with the press. */
void kui_input_release(KuiCtx *ctx, KuiStr code, KuiStr physical,
                       uint32_t kmods);
/* Lets go of every key the focused sink is holding, as if the user had
 * released them. Focus moves do this by themselves, and so does
 * kui_env_set(ctx, hz, false) - the OS stops delivering key events to a
 * window that lost the keyboard, so the release of anything held over an
 * app switch would never arrive, and reporting the loss is what lets go.
 * This is the same release for a host with a reason of its own. */
void kui_release_held_keys(KuiCtx *ctx);
/* Physical modifier state changed (KUI_KMOD_* bits). When it differs from
 * the last report, the root's on_modifiers message (KuiWindowEvents)
 * arrives with modifiers:{shift, ctrl, alt, super} in it; a root that
 * declares none hears nothing. */
void kui_input_modifiers(KuiCtx *ctx, uint32_t mods);
/* The next queued event, false when there is none. KuiEvent.event says
 * what happened; the payload is the message its handler declared, the
 * event's data in a field named for it - a map as itself, a string or a
 * number wrapped as {tag: msg, ...}, so kui_button(ctx, label,
 * kui_value_str("save")) is heard as {tag:"save"}, not as "save". kui_event_message and kui_event_data ("Messages", after the
 * values) read either shape. */
bool kui_poll_event(KuiCtx *ctx, KuiEvent *out);
/* A host that draws the UI over a world of its own - a game, a map, a 3D
 * view - asks these before it decides whose an input is (backlog F233;
 * Dear ImGui's WantCaptureMouse and WantCaptureKeyboard). Each answers as
 * of the last finished frame and the input fed since; feed kui every event
 * either way.
 *
 * kui_hit: the topmost node at (x, y), logical px, that blocks the world,
 * as a key; 0 for the world. A node kui takes the pointer on (a click, a
 * hover, a drag, an editor) blocks, and so does a box that paints - a
 * background, a border, an image - unless its host_hit is
 * KUI_HOST_HIT_PASS; any box whose host_hit is KUI_HOST_HIT_BLOCK does,
 * painted or not. Bare text and a box that paints nothing do not.
 *
 * kui_pointer_wants: whether the pointer is the UI's - over a node kui_hit
 * answers for, or held by something kui started (a press, a drag, a
 * slider, a scrollbar's thumb, a selection) whose release is kui's
 * wherever it lands; and everywhere while a menu is open or a modal is in
 * effect. Ask it before handing a press, a drag or a wheel to the world.
 *
 * kui_keyboard_wants: whether the keyboard is the UI's - an editor has
 * focus, the focused node is a key sink (on_key), or a menu is open. Keep
 * movement and hotkeys while it is false; a focused button still takes
 * Tab, Enter and Space. */
uint64_t kui_hit(KuiCtx *ctx, float x, float y);
bool kui_pointer_wants(KuiCtx *ctx);
bool kui_keyboard_wants(KuiCtx *ctx);

/* -- Host environment ---------------------------------------------------- */
/* These setters are the whole of C's `env`: the fields of kui_core's Env,
 * SystemEnv, WindowEnv and AudioEnv, one argument each, in the order
 * docs/props.md's Env table lists them (schema::ENV_FIELDS, the one
 * statement of the shape every binding's reading is pinned to). A C host is
 * the frame driver, so it writes the facts and has no reading of them back
 * - Rust's ui.env(), Lua's view(env) and Node's ctx.env() are the readers -
 * except the window id, which kui_ctx_window answers, and the backdrop a
 * window got, which kui_ctx_backdrop does. The two facts Lua and
 * Node derive or carry beside these (the frame budget, the viewport) are
 * the host's own numbers here. kui-ffi's tests hold these prototypes to the
 * table:
 *   kui_env_set         refresh_hz, focused          (Env)
 *   kui_env_set_system  appearance, accent, motion, locale  (SystemEnv:
 *                       what the user set in the OS, all four with an
 *                       "I cannot tell" reading that is the default)
 *   kui_env_set_window  window, custom_chrome, maximized, fullscreen,
 *                       controls_w, controls_h       (WindowEnv; the
 *                       controls rect flattened to its extent at the
 *                       window origin, the shape Lua also reads)
 *   kui_env_set_assistive  assistive                (SystemEnv's fifth:
 *                       whether an accessibility client is listening,
 *                       which is not a setting and has its own door)
 *   kui_env_set_contrast  contrast                  (SystemEnv's sixth:
 *                       the increased-contrast setting, newer than the
 *                       four and so a door of its own)
 *   kui_env_set_always_on_top  always_on_top       (WindowEnv's level:
 *                       what the host did about kui_always_on_top_get,
 *                       its own door so an older host has nothing to
 *                       recompile - declared beside the getter, below)
 *   kui_env_set_backdrop  backdrop                 (WindowEnv's backdrop:
 *                       what is behind the window's transparent pixels,
 *                       declared beside kui_env_set_always_on_top)
 *   kui_env_set_audio   device, live                (AudioEnv: what the
 *                       host's output device is doing)
 */
/* Host facts for views to read (refresh_hz <= 0 = unknown). Survives across
 * frames; set on change or every frame, either works. `focused` going
 * false lets go of every key the focused sink is holding (see
 * kui_release_held_keys): the synthetic releases are polled like any
 * event. */
void kui_env_set(KuiCtx *ctx, float refresh_hz, bool focused);
/* The OS light/dark setting, as kui_env_set_system takes it and Node and
 * Lua read back as "unknown"/"light"/"dark". Zero is unknown - a host that
 * never calls the setter reports that it cannot tell, rather than a guess a
 * view would paint. */
enum {
    KUI_APPEARANCE_UNKNOWN = 0,
    KUI_APPEARANCE_LIGHT = 1,
    KUI_APPEARANCE_DARK = 2,
};
/* The OS reduce-motion setting, zero unknown for the same reason.
 * KUI_MOTION_REDUCED is "the user asked for less animation"; nothing in the
 * core acts on it, since only a view knows which of its animations carries
 * meaning and which is decoration. */
enum {
    KUI_MOTION_UNKNOWN = 0,
    KUI_MOTION_FULL = 1,
    KUI_MOTION_REDUCED = 2,
};
/* What the user set in the OS, for views to read: a KUI_APPEARANCE_*, the
 * accent colour as 0xRRGGBBAA (0 = cannot tell, since a fully transparent
 * accent is not a colour anyone was given), a KUI_MOTION_*, and the UI
 * language as a BCP-47 tag ("en-US"; empty = cannot tell). The tag is
 * copied, so the KuiStr need not outlive the call; one longer than 31 bytes
 * or not ASCII is not a tag and reads back as unknown rather than as a
 * truncated one. kui does not parse it.
 *
 * Separate from kui_env_set because these change when the user opens a
 * settings app, not when a window moves: push them at startup and from the
 * OS's change notification. On a context handed to kui_run_with it is the
 * window's pin instead - see there. Adding a setter rather than arguments is also
 * what keeps this off KUI_ABI_VERSION - a host that never calls it is
 * unaffected, and one that does fails to link against an older library,
 * which is loud. */
void kui_env_set_system(KuiCtx *ctx, uint32_t appearance, uint32_t accent,
                        uint32_t motion, KuiStr locale);
/* Whether the user asked for more contrast, as kui_env_set_contrast takes it
 * and Node and Lua read back as "unknown"/"normal"/"more" (ADR 0069). Zero
 * is unknown. */
enum {
    KUI_CONTRAST_UNKNOWN = 0,
    KUI_CONTRAST_NORMAL = 1,
    KUI_CONTRAST_MORE = 2,
};
/* The increased-contrast setting - macOS's Increase Contrast, a Windows
 * high contrast theme - for views to read as env.system.contrast and for a
 * `when` entry's `contrast = "more"`. Push it at startup and on the OS's
 * change notification; kui_env_set_system leaves it alone. Its own setter
 * so kui_env_set_system keeps its four arguments: additive, off
 * KUI_ABI_VERSION. An out-of-range code is ignored. */
void kui_env_set_contrast(KuiCtx *ctx, uint32_t contrast);
/* Whether assistive technology is listening, as kui_env_set_assistive takes
 * it and Node and Lua read back as "unknown"/"none"/"listening". Zero is
 * unknown: a host with no accessibility bridge reports that it cannot
 * tell, which is the honest default and what a headless core says. */
enum {
    KUI_ASSISTIVE_UNKNOWN = 0,
    KUI_ASSISTIVE_NONE = 1,
    KUI_ASSISTIVE_LISTENING = 2,
};
/* Whether an accessibility client has asked for the tree, for views to
 * read as env.system.assistive - the reading that changes what a view
 * *says* rather than what it draws: an alert announces when something is
 * listening and blinks when nothing is. kui_access_attach's bridge sets it
 * itself. A host that bridges the platform's
 * accessibility API pushes KUI_ASSISTIVE_LISTENING when a client first asks
 * it for the tree (any client: a probe, an inspector, a screen reader) and
 * KUI_ASSISTIVE_NONE if the platform ever says the client left - which, of
 * the AccessKit adapters, only AT-SPI does; on macOS and Windows the
 * reading rises once and stays. kui_env_set_system leaves it alone, so a
 * host re-pushing the settings on an OS notification keeps it. Its own
 * setter rather than a fifth argument on kui_env_set_system because it is
 * not a setting and does not arrive with them, and because a setter is
 * additive where an argument is an ABI break: off KUI_ABI_VERSION, like
 * kui_env_set_audio. */
void kui_env_set_assistive(KuiCtx *ctx, uint32_t assistive);
/* The host's audio output device, as kui_env_set_audio takes it and Node
 * and Lua read back as "closed"/"opening"/"open"/"failed". Zero is closed,
 * which is what a host that never calls the setter - or has no device -
 * reports. */
enum {
    KUI_AUDIO_DEVICE_CLOSED = 0,
    KUI_AUDIO_DEVICE_OPENING = 1,
    KUI_AUDIO_DEVICE_OPEN = 2,
    KUI_AUDIO_DEVICE_FAILED = 3,
};
/* What the host's output device is doing, for views to read: a
 * KUI_AUDIO_DEVICE_*, and how many playbacks are started or waiting on the
 * open - a play that waits counts from the frame it was asked until the
 * open answers, and one the device then refuses leaves the count on the
 * apply that refuses it. A fact, not a verb - nothing here
 * closes the device; the host that
 * opened it does that once it has been idle a while. Worth pushing because
 * an open stream is a real-time thread whether or not anything plays,
 * which is the whole of an idle app's CPU once it has held a sound: a
 * view that shows the device still open long after its last sound is
 * showing a bug that otherwise only `top` can see. Push it every frame,
 * or on change; either works. Additive, like kui_env_set_system, and off
 * KUI_ABI_VERSION for the same reason. */
void kui_env_set_audio(KuiCtx *ctx, uint32_t device, uint32_t live);
/* -- Theme --------------------------------------------------------------- */
/* The colours a view paints with, as roles rather than values, derived from
 * the two facts above: the appearance picks the base, the accent recolours
 * it. The Theme table in the repository's docs/props.md lists every role
 * with the value it takes on each base.
 *
 * The stock widgets read it already - kui_button_with, the context menu,
 * the tooltip, the field, the scrollbars, the focus ring, and any text
 * whose `color` is zero - so a host that pushes the OS appearance through
 * kui_env_set_system and does nothing else already follows the OS. Read it
 * for paint of your own:
 *
 *   KuiTheme t = KUI_THEME_INIT;
 *   kui_theme(ctx, &t);
 *   spec.bg = t.surface;
 *
 * The roles are kui_core::schema::THEME_ROLES field for field and in that
 * order; kui-ffi's tests hold this struct to that table. Fields are
 * 0xRRGGBBAA. */
typedef struct KuiTheme {
    uint32_t size; /* = sizeof(KuiTheme) in, bytes filled out */
    /* KUI_APPEARANCE_* - which base this came from. UNKNOWN is the dark
     * base, without claiming the user chose it: what kui painted before
     * there were themes, which is why following the OS is the default. */
    uint32_t appearance;
    /* What a disabled control's opacity is multiplied by. */
    float disabled_opacity;
    uint32_t bg;
    uint32_t surface;
    uint32_t raised;
    uint32_t sunken;
    uint32_t border;
    uint32_t border_strong;
    uint32_t fg;
    uint32_t muted;
    uint32_t faint;
    uint32_t accent;
    uint32_t accent_hover;
    uint32_t accent_pressed;
    uint32_t on_accent;
    uint32_t accent_soft;
    uint32_t selection;
    uint32_t focus_ring;
    uint32_t hover;
    uint32_t pressed;
    uint32_t success;
    uint32_t warning;
    uint32_t danger;
    uint32_t scrollbar;
    uint32_t scrollbar_active;
} KuiTheme;
#define KUI_THEME_INIT ((KuiTheme){ .size = sizeof(KuiTheme) })

/* This window's palette as of the current or last frame. False for a bad
 * context, a NULL out, or a reservation below the ABI-1 layout. Read in a
 * component's fill, the palette is checked before a replay: a fill that
 * drew from it runs again when it changes. */
bool kui_theme(KuiCtx *ctx, KuiTheme *out);
/* Keep following the OS's light/dark, but paint this accent instead of the
 * OS's - a host with a brand colour. 0xRRGGBBAA; zero goes back to
 * following the OS for the accent too, which is the default. Everything
 * that comes off the accent moves with it: the button's hover and pressed
 * shades, the label on it (black or white by luminance), the selection
 * tint and the focus ring. */
void kui_theme_set_accent(KuiCtx *ctx, uint32_t accent);
/* Pin the whole palette: exactly these colours, following neither the OS's
 * appearance nor its accent. NULL goes back to deriving both. Read one with
 * kui_theme and change the roles you mean to change rather than zeroing a
 * fresh struct - a zeroed role is transparent, not "leave it alone". */
void kui_theme_set(KuiCtx *ctx, const KuiTheme *theme);
/* The stock palette for `appearance` (a KUI_APPEARANCE_*) under `accent`
 * (0xRRGGBBAA, zero for kui's own), with no context: where a palette of
 * your own starts, or each half of a pair. False for a NULL out or a
 * reservation below the ABI-1 layout. */
bool kui_theme_derive(uint32_t appearance, uint32_t accent, KuiTheme *out);
/* One palette for each appearance (ADR 0061), picked from what
 * kui_env_set_system reports every frame, so a skin's light and dark
 * halves follow the OS with nothing more from you. Either NULL goes back to
 * deriving both. Start each half from kui_theme_derive. */
void kui_theme_set_pair(KuiCtx *ctx, const KuiTheme *light, const KuiTheme *dark);

/* The sizes the stock widgets are built from - the palette's other axis
 * (kui_core::metrics): kui_core::schema::METRIC_ROLES field for
 * field and in that order; kui-ffi's tests hold this struct to that table.
 * Logical px, before the scale factor, which the renderer applies after.
 * Read it so a control of your own agrees with the stock ones:
 *
 *   KuiMetrics m = KUI_METRICS_INIT;
 *   kui_metrics(ctx, &m);
 *   spec.radius = m.radius; spec.pad_l = m.control_pad_x;
 */
typedef struct KuiMetrics {
    uint32_t size; /* = sizeof(KuiMetrics) in, bytes filled out */
    float control_text;   /* a button's label */
    float chrome_text;    /* a menu row, a menu-bar title, the titlebar's title */
    float hint_text;      /* a tooltip */
    float radius;         /* every stock surface's corner */
    float radius_inner;   /* a row inside one: a menu row, a menu-bar title */
    float control_pad_x;  /* a button's padding */
    float control_pad_y;
    float field_pad_x;    /* a text field's */
    float field_pad_y;
    float hint_pad_x;     /* a tooltip's */
    float hint_pad_y;
    float menu_pad_x;     /* a menu row's; a menu-bar title's is 2 px shorter */
    float menu_pad_y;
    float menu_width;     /* a menu panel's width */
    float menu_bar_h;     /* the drawn menu bar's height */
    float titlebar_h;     /* the titlebar strip: 32 on Windows, 34 elsewhere, or the window's
                             own where the runner knows it (KuiRunConfig.titlebar; under macOS
                             custom chrome the measured window.controls_h, which the strip is
                             drawn at whatever this says) */
} KuiMetrics;
#define KUI_METRICS_INIT ((KuiMetrics){ .size = sizeof(KuiMetrics) })

/* The metrics in effect. False for a bad context, a NULL out, or a
 * reservation below the ABI-1 layout. Checked before a replay as
 * kui_theme's palette is. */
bool kui_metrics(KuiCtx *ctx, KuiMetrics *out);
/* Make these the frame's: every stock widget from the next node on is
 * built from them. NULL restores the stock set. Read one with kui_metrics
 * and change the fields you mean to change rather than zeroing a fresh
 * struct - a zeroed metric is zero, not "leave it alone". Density is the
 * host's to choose; nothing in the OS is followed. */
void kui_metrics_set(KuiCtx *ctx, const KuiMetrics *metrics);

/* -- Tokens ----------------------
 *
 * The app's own named colours and lengths, beside the theme's roles and
 * the metrics'. A colour token has a value per base - the same one twice
 * for a colour that does not follow the appearance - and a length token
 * is a number: logical px where the slot is a length, the number itself
 * where it is not (an opacity). The theme's disabled opacity is a role
 * of the length kind, "disabled_opacity" (ADR 0049). Declared whole with kui_tokens_set into the table of
 * whoever is drawing: the host's outside a plugin's kui_ext_view, the
 * plugin's own inside it, so a guest's declaration never replaces the
 * host's palette. A plugin reads the host's names through the same two
 * readers - its own table first, then the host's.
 *
 * A C prop carries no reference (KuiSpec.bg is a bare uint32_t), so read
 * the value back and write it:
 *
 *   KuiColorToken colors[] = {
 *     { KUI_STR("peach"), 0xffcc99ffu, 0xffcc99ffu },
 *     { KUI_STR("ink"),   0x111111ffu, 0xeeeeeeffu },
 *   };
 *   KuiLengthToken lengths[] = { { KUI_STR("side_w"), 132.0f } };
 *   kui_tokens_set(ctx, colors, 2, lengths, 1);
 *   uint32_t peach; kui_token_color(ctx, KUI_STR("peach"), &peach);
 *
 * A name a theme or metrics role owns ("surface", "radius") is dropped
 * with a `reserved-token` warning; asking for one answers with the role.
 * Both structs are [in] arrays: an append moves the stride and is a bump. */
typedef struct KuiColorToken {
    KuiStr name;
    uint32_t light; /* 0xRRGGBBAA on the light base */
    uint32_t dark;  /* 0xRRGGBBAA on the dark base, and on an unknown appearance */
} KuiColorToken;
typedef struct KuiLengthToken {
    KuiStr name;
    float value; /* logical px, before the scale factor */
} KuiLengthToken;
/* Replace the drawing origin's table with these. Either array may be NULL
 * with a zero count. */
void kui_tokens_set(KuiCtx *ctx, const KuiColorToken *colors, size_t color_count,
                    const KuiLengthToken *lengths, size_t length_count);
/* This frame's value for a colour token or a theme role, by name. False
 * for a name nothing declared or one that is a length (both also raise
 * `unknown-token`, once per name), a bad context or a NULL out. */
bool kui_token_color(KuiCtx *ctx, KuiStr name, uint32_t *out);
/* The same for a length token or a metrics role, in logical px. */
bool kui_token_length(KuiCtx *ctx, KuiStr name, float *out);

/* -- Derived tokens ----------------------
 *
 * A colour computed from another: a name, the colour token or theme role
 * it derives from, and a chain of ops folded over it in order, each a
 * verb and its operands. The core resolves it on read, so a recipe over a
 * themed source runs on the half in effect, and the devtools list it
 * with its recipe. Added to the drawing origin's table after
 * kui_tokens_set, and read back like any other token:
 *
 *   KuiColorOp lit[]  = { { KUI_OP_LIFT, 0.3f, {0} } };
 *   KuiColorOp wash[] = { { KUI_OP_LIFT, 0.3f, {0} }, { KUI_OP_ALPHA, 0.5f, {0} } };
 *   KuiColorOp ink[]  = { { KUI_OP_READABLE, 4.5f, KUI_STR("black") } };
 *   KuiDerivedToken derived[] = {
 *     { KUI_STR("peach_lit"),  KUI_STR("peach"), lit,  1 },
 *     { KUI_STR("peach_wash"), KUI_STR("peach"), wash, 2 },
 *     { KUI_STR("peach_ink"),  KUI_STR("peach"), ink,  1 },
 *     { KUI_STR("accent2"),    KUI_STR("accent"), NULL, 0 },   // an alias of the role
 *   };
 *   kui_tokens_derive(ctx, derived, 4);
 *   uint32_t lit; kui_token_color(ctx, KUI_STR("peach_lit"), &lit);
 *
 * The verbs: KUI_OP_LIFT / KUI_OP_DARKEN move toward white / black by
 * `t`; KUI_OP_RAISE toward the front of whichever base is in effect;
 * KUI_OP_ALPHA sets the alpha to `t`; KUI_OP_MIX moves toward the token
 * `other` names by `t`; KUI_OP_READABLE moves toward black or white -
 * whichever reads on `other` - until it clears the ratio `t` on it.
 * `other` is empty for the first four and a name for the last two.
 *
 * A source that is no colour token declared before it and no theme role
 * drops that token with `unknown-token` (naming both), so the rest of the
 * call still lands. An op that is malformed - `op` past KUI_OP_READABLE,
 * `other` given to a verb that takes none or missing from one that does -
 * makes the call return false and add nothing. Both structs are [in]
 * arrays: an append moves the stride and is a bump. */
enum {
    KUI_OP_LIFT = 0, KUI_OP_DARKEN = 1, KUI_OP_RAISE = 2,
    KUI_OP_ALPHA = 3, KUI_OP_MIX = 4, KUI_OP_READABLE = 5
};
typedef struct KuiColorOp {
    uint8_t op;    /* KUI_OP_* */
    float t;       /* the amount, alpha, or contrast ratio */
    KuiStr other;  /* a colour token or role name for MIX and READABLE; empty otherwise */
} KuiColorOp;
typedef struct KuiDerivedToken {
    KuiStr name;
    KuiStr from;            /* a colour token declared before this one, or a theme role */
    const KuiColorOp *ops;  /* NULL with a zero count is an alias */
    size_t op_count;
} KuiDerivedToken;
bool kui_tokens_derive(KuiCtx *ctx, const KuiDerivedToken *derived, size_t count);

/* -- Family tokens ----------------------
 *
 * A font family by a fallback list (ADR 0049): a name and the family
 * names it tries in order - "sans", "serif", "mono", or an installed or
 * loaded family's - the first that resolves picked by the core when the
 * call lands and again when the fonts change. Added to the drawing
 * origin's table after kui_tokens_set, as kui_tokens_derive adds:
 *
 *   KuiStr code[] = { KUI_STR("JetBrains Mono"), KUI_STR("Menlo"), KUI_STR("mono") };
 *   KuiFamilyToken families[] = { { KUI_STR("code"), code, 3 } };
 *   kui_tokens_families(ctx, families, 1);
 *   uint32_t family; uint64_t font;
 *   if (kui_token_family(ctx, KUI_STR("code"), &family, &font)) {
 *     style.family = family; style.font = font;
 *   }
 *
 * A list nothing matches is sans, with `unknown-family`, and so is a NULL
 * `names` or a zero name_count (whatever the count with NULL): a token
 * that is always sans. A token named for a stock family or a role is
 * dropped with `reserved-token`. A C style
 * carries a KUI_FONT_* and a handle rather than a name, so read the pick
 * back: kui_token_family fills the two KuiTextStyle fields, `font` 0 for
 * a stock family. False for a name nothing declared or one of another
 * kind (both also raise `unknown-token`), a bad context or a NULL out.
 * KuiFamilyToken is an [in] array: an append moves the stride and is a
 * bump. */
typedef struct KuiFamilyToken {
    KuiStr name;
    const KuiStr *names; /* in preference order */
    size_t name_count;
} KuiFamilyToken;
void kui_tokens_families(KuiCtx *ctx, const KuiFamilyToken *families, size_t count);
/* Load a DTCG token file, or a Resolver Module document that composes
 * several (ADR 0062), and add its tokens to the drawing origin's table, as
 * kui_tokens_derive adds: colours with a light and a dark half, dimensions
 * and numbers as lengths, font families. `prefix` fronts every name
 * ("brand" makes color.ink brandColorInk); empty names them by their paths
 * alone (colorInk).
 *
 *   if (!kui_tokens_load_dtcg(ctx, KUI_STR("brand.resolver.json"),
 *                             KUI_STR("brand"), KUI_STR("density=compact"))) {
 *     KuiStr why; kui_tokens_dtcg_error(ctx, &why); ...
 *   }
 *
 * `inputs` picks a resolver's other modifiers' contexts as name=context
 * pairs separated by ';' or ','; a modifier left out takes its default.
 * @modifier, @light, @dark and @rem set the loader instead: the modifier
 * whose contexts are the halves (found by its contexts when it is not
 * "theme"), their names, and px in a rem (16). False, adding nothing, when
 * the file will not read or parse or cannot be resolved. A token kui has
 * no kind for is skipped with a `dtcg-skipped` warning naming its path. */
bool kui_tokens_load_dtcg(KuiCtx *ctx, KuiStr path, KuiStr prefix, KuiStr inputs);
/* Why the last kui_tokens_load_dtcg said false; false (out untouched) when
 * it succeeded or none has run. Borrowed until the next call. */
bool kui_tokens_dtcg_error(KuiCtx *ctx, KuiStr *out);

/* -- Channels (docs/adr/0065-a-data-channel.md) ----------------------------
 *
 * Bulk data the core owns and a handle names: a table of named columns of
 * one length - numbers, integers or strings - immutable once finished. A
 * host builds one column at a time and holds the KuiChannel for as long as
 * the data should live; kui_channel_handle makes the value that names it,
 * for a component's props or a message, and a reader - a plugin, a Lua
 * script, a Node worker - resolves the handle to read by row and column,
 * never copying the whole. */
typedef struct KuiChannelBuilder KuiChannelBuilder;
typedef struct KuiChannel KuiChannel;
/* Copy arbitrary bytes once. The getter borrows them until channel_free,
 * writes the length and returns NULL for a table or a missing channel. */
KuiChannel *kui_channel_bytes(const uint8_t *data, size_t len);
const uint8_t *kui_channel_get_bytes(const KuiChannel *ch, size_t *len);
/* A builder with no columns; kui_channel_finish consumes it. */
KuiChannelBuilder *kui_channel_new(void);
/* Add a column of count values, copied; false on a NULL builder. */
bool kui_channel_add_f64(KuiChannelBuilder *b, KuiStr name, const double *values, size_t count);
bool kui_channel_add_i64(KuiChannelBuilder *b, KuiStr name, const int64_t *values, size_t count);
bool kui_channel_add_str(KuiChannelBuilder *b, KuiStr name, const KuiStr *values, size_t count);
/* The channel, yours until kui_channel_free; the builder is consumed either
 * way. NULL for columns of two lengths or a name given twice, the reason in
 * kui_channel_error (borrowed until the next call on this thread), which
 * also says why the last kui_channel_reduce answered false. */
KuiChannel *kui_channel_finish(KuiChannelBuilder *b);
bool kui_channel_error(KuiStr *out);
/* The channel a handle value names, held anew (free it), or NULL when the
 * value is no handle or nobody holds the channel. */
KuiChannel *kui_channel_resolve(const KuiValue *handle);
void kui_channel_free(KuiChannel *ch);
/* A new value naming the channel, for props or a message; free it with
 * kui_value_free. It does not hold the channel. */
KuiValue *kui_channel_handle(const KuiChannel *ch);
size_t kui_channel_len(const KuiChannel *ch);
uint64_t kui_channel_rev(const KuiChannel *ch);
/* The index of the column called name, or -1. */
int32_t kui_channel_column(const KuiChannel *ch, KuiStr name);
/* A cell as a number (an integer widened), or a string borrowed while you
 * hold ch; false for another column kind or out of range. */
bool kui_channel_get_f64(const KuiChannel *ch, size_t row, size_t col, double *out);
bool kui_channel_get_str(const KuiChannel *ch, size_t row, size_t col, KuiStr *out);
/* Column col over rows [from, to) in at most `buckets` buckets of near one
 * size - one a row when the range has fewer, `to` past the end stopped at
 * it - for a chart's pixel columns without reading every row (backlog C95).
 * out takes KUI_CHANNEL_BUCKET doubles a bucket and needs room for
 * `buckets` of them: the least, greatest, first and last value, then the
 * row each was read from (the channel's row, exact as a double). *count is
 * how many were written, 0 for an empty range. NaN is skipped; a bucket of
 * only NaN is NaN at its first row. False for NULL, no column col, or a
 * column that is not numbers, the reason in kui_channel_error. */
#define KUI_CHANNEL_BUCKET 8
bool kui_channel_reduce(const KuiChannel *ch, size_t col, size_t from, size_t to, size_t buckets,
                        double *out, size_t *count);
/* The next revision of ch's identity: its rows, then the builder's
 * (backlog C147) - each of ch's columns named, of its kind (integers widen
 * into a number column, and numbers widen a column of integers, its rows so
 * far read as numbers from the new revision on), all of one length - with
 * the oldest rows past cap
 * gone when cap is above 0. ch's rows are shared with it, not copied, so a
 * growing log costs its new lines. The builder is consumed either way; ch
 * is untouched and still yours. NULL on a mismatch, the reason in
 * kui_channel_error. */
KuiChannel *kui_channel_append(const KuiChannel *ch, KuiChannelBuilder *rows, size_t cap);
/* A view built in Rust (backlog C148). The rows - all, or the n_within of
 * within in its order - whose number in column col is at least min and at
 * most max (min == max for one value, -INFINITY / INFINITY for an open
 * end; NaN is in no range), or whose string is text (KUI_CHANNEL_EQUAL) or
 * holds it (KUI_CHANNEL_CONTAINS, or KUI_CHANNEL_CONTAINS_ANY_CASE whatever
 * its letters' case); kui_channel_sort's, ordered by col, least first or
 * greatest with descending, ties in order and NaN last. out has room for
 * the channel's length, or n_within; *count is how many were written.
 * False for NULL, no column col, a column of the other kind, or a row past
 * the end, the reason in kui_channel_error. kui_channel_take makes a new
 * channel of the n rows given, in that order. */
#define KUI_CHANNEL_EQUAL 0
#define KUI_CHANNEL_CONTAINS 1
#define KUI_CHANNEL_CONTAINS_ANY_CASE 2
bool kui_channel_filter_f64(const KuiChannel *ch, size_t col, double min, double max,
                            const size_t *within, size_t n_within, size_t *out, size_t *count);
bool kui_channel_filter_str(const KuiChannel *ch, size_t col, KuiStr text, int32_t how,
                            const size_t *within, size_t n_within, size_t *out, size_t *count);
bool kui_channel_sort(const KuiChannel *ch, size_t col, bool descending, const size_t *within,
                      size_t n_within, size_t *out, size_t *count);
KuiChannel *kui_channel_take(const KuiChannel *ch, const size_t *rows, size_t n);
/* A channel's intervals on lanes (ADR 0075): column start to start + len
 * (len -1: points) on the lanes column lane names (-1: one lane), built
 * once; NULL for a column that is not numbers, the reason in
 * kui_channel_error. kui_channel_lanes_window writes lane's runs reaching
 * into [v0, v1] at the detail where an interval at least min long is a run
 * of its own (a pixel's width: about a run a pixel, whatever the rows
 * behind them) - KUI_CHANNEL_RUN doubles each, its start, end, row (-1 for
 * a strip of several) and how many it holds - the first `room` of them,
 * *count how many were written. */
typedef struct KuiChannelLanes KuiChannelLanes;
#define KUI_CHANNEL_RUN 4
KuiChannelLanes *kui_channel_lanes(const KuiChannel *ch, size_t start, int32_t len, int32_t lane);
void kui_channel_lanes_free(KuiChannelLanes *l);
size_t kui_channel_lanes_count(const KuiChannelLanes *l);
bool kui_channel_lanes_extent(const KuiChannelLanes *l, double *lo, double *hi);
bool kui_channel_lanes_window(const KuiChannelLanes *l, size_t lane, double v0, double v1, double min,
                              double *out, size_t room, size_t *count);
bool kui_token_family(KuiCtx *ctx, KuiStr name, uint32_t *family, uint64_t *font);

/* The frame clock for transitions (monotonic seconds, any origin). Set before
 * each kui_frame_begin, and before handing the context input after the host
 * sat idle, so kui_now read in an event's answer is the time it runs at
 * (backlog F139); never setting it makes transitions snap. */
void kui_set_time(KuiCtx *ctx, double now_secs);
/* The frame clock as kui_set_time last set it, 0 before any (backlog
 * F134): what a view reads a deadline off - a toast's expiry, a sequence's
 * beats - so that a test moving the clock moves them with the tweens. */
double kui_now(KuiCtx *ctx);
/* The display scale factor of the frame being built, or the last one: the
 * scale kui_frame_begin was given (backlog C127). A plugin's view, drawn
 * in a frame its host began, reads it here to land an edge on a whole
 * physical pixel - floorf(x * s + 0.5f) / s - which a whole logical px is
 * at integer scales only. 1 before any frame. */
float kui_scale(KuiCtx *ctx);
/* A frame at a time on that clock (backlog F135): kui_request_frame_at
 * asks for one - a toast's expiry, a sequence's next beat - and nothing is
 * owed until then, so kui_animating stays false; the earliest time asked
 * for wins, and one already past is a frame now. Under kui_run the runner
 * sleeps to it. A host driving its own window reads kui_next_frame_at,
 * INFINITY when nothing was asked for, and draws a frame once its clock
 * reaches it. */
void kui_request_frame_at(KuiCtx *ctx, double at);
double kui_next_frame_at(KuiCtx *ctx);
/* One-shot messages. An ID is local to the current window and component
 * instance. Reusing the ID replaces its pending message. Replay keeps
 * the deadline and unmount cancels it. The first three calls consume
 * message even on failure. An empty ID or invalid time returns false.
 * Poll for event "timer" with the original message after the frame.
 * after uses milliseconds, at uses seconds on the kui_now clock.
 * next_frame requests the following frame. cancel returns whether the
 * owner had a pending message with this ID. */
bool kui_timer_after(KuiCtx *ctx, KuiStr id, double ms, KuiValue *message);
bool kui_timer_at(KuiCtx *ctx, KuiStr id, double seconds, KuiValue *message);
bool kui_timer_next_frame(KuiCtx *ctx, KuiStr id, KuiValue *message);
bool kui_timer_cancel(KuiCtx *ctx, KuiStr id);
/* The exit the node `key` leaves by if it leaves in the frame that
 * finishes next (backlog F136), over the `exit` its spec declared: a card
 * a button throws aside is removed in the same frame, with no frame drawn
 * first to aim it. Call it from an event handler or from the view of the
 * frame that drops the node; it is cleared when that frame finishes. It
 * aims a node that declares an exit, with that node's transition_ms.
 * Read during the call; NULL names nothing. */
void kui_exit_with(KuiCtx *ctx, uint64_t key, const KuiEnter *exit);
/* True when the last frame left a transition mid-flight: draw another frame
 * without waiting for input. */
bool kui_animating(KuiCtx *ctx);
/* The same by kind: the KUI_OWED_* bits of what the last
 * frame left owed. A host draws another frame for any of them, so
 * kui_animating is `kui_owed(ctx) != 0`; a test masks KUI_OWED_CYCLE off to
 * wait for the transitions to run out under a keyframe `repeat` cycle,
 * which never ends and so never lets kui_animating clear. */
enum {
    KUI_OWED_TRANSITION = 1,  /* a finite transition (a leg, a spring) mid-flight */
    KUI_OWED_CYCLE = 2,       /* a keyframe cycle running: always, while its node is drawn */
    KUI_OWED_DEPART = 4,      /* an exit animation still departing */
    KUI_OWED_REQUESTED = 8,   /* an `animate` node: a frame the view asked for */
    KUI_OWED_AUTOSCROLL = 16, /* a held drag scrolling its container */
    KUI_OWED_SCROLL = 32,     /* a container easing to a reveal or a set_scroll */
};
uint32_t kui_owed(KuiCtx *ctx);
/* Why frames run. kui_frame_cause is the KUI_FRAME_CAUSE_*
 * bits of the frame being built — between frames, the last one: the input
 * the kui_input_* calls handed the core since the frame before began, by
 * kind, what the host noted with kui_note_frame_cause, and
 * KUI_FRAME_CAUSE_OWED when the frame before left one owed. Kept always; zero is a frame nothing asked
 * for. kui_set_frame_trace(true) also keeps a digest of every finished
 * frame's draw data: kui_frame_unchanged is 1 when the last frame drew
 * exactly what the one before drew, 0 when it did not, -1 untraced or on
 * the first traced frame. Who holds an owed frame (the Rust and Node
 * `owed_by`) is not read from C. */
enum {
    KUI_FRAME_CAUSE_POINTER_MOVE = 1,      /* the pointer moved over the window */
    KUI_FRAME_CAUSE_POINTER_LEAVE = 2,     /* the pointer left the window */
    KUI_FRAME_CAUSE_BUTTON = 4,            /* a mouse button, or a force click */
    KUI_FRAME_CAUSE_WHEEL = 8,             /* a wheel or trackpad scroll, momentum included */
    KUI_FRAME_CAUSE_KEY = 16,              /* a key went down or up */
    KUI_FRAME_CAUSE_MODIFIERS = 32,        /* the modifier keys changed */
    KUI_FRAME_CAUSE_TEXT = 64,             /* text typed, committed or pasted */
    KUI_FRAME_CAUSE_PREEDIT = 128,         /* an input method's composition changed */
    KUI_FRAME_CAUSE_ACCESS = 256,          /* assistive technology asked for an action */
    KUI_FRAME_CAUSE_FILE_DRAG = 512,       /* files dragged over, dropped, or taken away */
    KUI_FRAME_CAUSE_FILES = 1024,          /* a file dialog answered */
    KUI_FRAME_CAUSE_FIRST = 2048,          /* the window's first frame */
    KUI_FRAME_CAUSE_WAKE = 4096,           /* the app woke the loop from another thread */
    KUI_FRAME_CAUSE_HOST = 8192,           /* the host asked for a frame */
    KUI_FRAME_CAUSE_RESIZE = 16384,        /* the window changed size */
    KUI_FRAME_CAUSE_SCALE = 32768,         /* the window changed scale */
    KUI_FRAME_CAUSE_FOCUS = 65536,         /* the window gained or lost the keyboard */
    KUI_FRAME_CAUSE_OCCLUSION = 131072,    /* the window was uncovered */
    KUI_FRAME_CAUSE_APPEARANCE = 262144,   /* the system's appearance or settings changed */
    KUI_FRAME_CAUSE_CARET = 524288,        /* the caret's blink changed phase */
    KUI_FRAME_CAUSE_RETRY = 1048576,       /* the surface refused the last frame; tried again */
    KUI_FRAME_CAUSE_OVERDUE = 2097152,     /* a frame held for the display, drawn anyway */
    KUI_FRAME_CAUSE_DEVICE = 4194304,      /* the graphics device was reopened */
    KUI_FRAME_CAUSE_AFTER_FRAME = 8388608, /* the last frame's own events were answered */
    KUI_FRAME_CAUSE_ELSEWHERE = 16777216,  /* something reached the app in another window */
    KUI_FRAME_CAUSE_MENU = 33554432,       /* a menu was answered */
    KUI_FRAME_CAUSE_AUDIO = 67108864,      /* a sound's event was routed */
    KUI_FRAME_CAUSE_SMOKE = 134217728,     /* a smoke run's frame counter */
    KUI_FRAME_CAUSE_OWED = 268435456,      /* the last frame left one owed (kui_owed) */
};
void kui_set_frame_trace(KuiCtx *ctx, bool on);
uint32_t kui_frame_cause(KuiCtx *ctx);
void kui_note_frame_cause(KuiCtx *ctx, uint32_t cause);
int32_t kui_frame_unchanged(KuiCtx *ctx);
/* Rasterize outline glyphs as LCD subpixel coverage (KUI_QUAD_GLYPH_SUBPIXEL)
 * instead of alpha masks. Only turn it on if your renderer blends per
 * channel. Flipping it re-rasterizes every glyph. */
void kui_set_subpixel_text(KuiCtx *ctx, bool on);
/* Draw a faded subtree as one picture (ADR 0056): a node whose own
 * opacity is under 1 has its subtree's quads emitted between a
 * KUI_QUAD_GROUP_BEGIN and a KUI_QUAD_GROUP_END, unfaded by it, the end
 * carrying its fade, so a label on its own fill and two overlapping
 * pieces fade as one. kui_run turns it on; turn it on for a renderer of
 * your own once it draws groups, or leave it off and every quad of a
 * faded subtree carries its fade, as before. Off by default. ABI 37. */
void kui_set_opacity_groups(KuiCtx *ctx, bool on);
/* Byte budget for the shaped-text cache: every text a frame draws is shaped
 * once and kept; past this many (estimated) bytes the least recently drawn
 * entries go at the start of the next frame, never what the last frame
 * drew. Default 64 MB. A terminal streaming new lines lowers it, a viewer
 * that wants every page it showed kept warm raises it. */
void kui_set_text_cache_budget(KuiCtx *ctx, size_t bytes);
/* What that cache holds, in the estimated bytes the budget is charged
 * against. */
size_t kui_text_cache_bytes(KuiCtx *ctx);
/* Window facts for views (widgets adapt to them). `window` is which window
 * this context draws - KUI_WINDOW_MAIN, or the id a KUI_CMD_OPEN carried -
 * and every KuiEvent it hands out says so. controls_w/h > 0 describe the
 * top-left keep-out rect of OS-drawn controls (macOS traffic lights under
 * custom chrome). */
void kui_env_set_window(KuiCtx *ctx, uint32_t window, bool custom_chrome,
                        bool maximized, bool fullscreen, float controls_w,
                        float controls_h);
/* Pops the next window command into out: what chrome nodes asked for since
 * the last drain, and the KUI_CMD_OPEN / KUI_CMD_CLOSE the declared window
 * set decided at the last kui_frame_finish. Returns false, writing nothing,
 * when there is none - or when out->size is below the layout this library
 * knows (start from KUI_WINDOW_COMMAND_INIT), leaving the command queued.
 * Call after each input dispatch and each frame until it returns false:
 *
 *     KuiWindowCommand cmd = KUI_WINDOW_COMMAND_INIT;
 *     while (kui_take_window_command(ctx, &cmd)) {
 *         switch (cmd.kind) {
 *         case KUI_CMD_OPEN:  open a window for cmd.window with cmd.config; break;
 *         case KUI_CMD_CLOSE: close window cmd.window (exit if KUI_WINDOW_MAIN); break;
 *         case KUI_CMD_SET_SIZE: resize cmd.window to cmd.width x cmd.height; break;
 *         ...
 *         }
 *     }
 */
bool kui_take_window_command(KuiCtx *ctx, KuiWindowCommand *out);
/* Declares that a window named `name` exists this frame. It opens on the
 * first frame any window's
 * frame declares it - cfg is read then and never again (NULL means
 * KUI_WINDOW_CONFIG_INIT), because the user owns a window's geometry once
 * it exists - and closes on the first frame none does. The KUI_CMD_OPEN /
 * KUI_CMD_CLOSE arrive through kui_take_window_command; the app hears
 * of them through kui_poll_event only as the on_window message
 * kui_window_declare_with declares. A window the user closed (kui_window_closed) stays closed
 * while it is still declared - stop declaring it, then declare it again -
 * and says so with the "window-declared-while-closed" warning. Two
 * declarations of one name that disagree on the frame it opens warn
 * "duplicate-window-config"; the lowest declaring window's first one
 * wins. Call between kui_frame_begin and kui_frame_finish.
 *
 * A cfg with kind = KUI_WINDOW_KIND_POPUP (start from
 * KUI_WINDOW_POPUP_INIT) declares a menu surface instead: open it
 * borderless, off the taskbar, without activating it, placed against
 * cfg->anchor_* resolved into screen coordinates against cmd.owner's
 * position - and while it is up, route cmd.owner's key input to it and
 * leave the owner's env `focused` true, so the field that opened it keeps
 * its ring while the arrows walk the list. Report a press outside it or an
 * Escape with kui_window_dismissed; you close it when the app stops
 * declaring it, and the core closes it for you when its owner closes. */
void kui_window_declare(KuiCtx *ctx, KuiStr name, const KuiWindowConfig *cfg);
/* kui_window_declare, with the messages the window's lifecycle arrives as
 * (ADR 0048): the onWindow and onDismiss of its entry in the window set.
 * Its opening and closing arrive as `on_window` with window:{phase:
 * "opened"|"closed", id} in it, on whichever window's frame noticed, and a
 * popup's dismissal (kui_window_dismissed) as `on_dismiss` with
 * dismiss:{reason, id}. The message is what names the window, so the data
 * does not. Unlike cfg they are read on every declaration, and a closed
 * window's are the last ones declared - it has no frame left to declare
 * anything. Consumes both (NULL for one you do not hear), also when the
 * call is refused, as kui_select_with does. A new function of ABI 33. */
void kui_window_declare_with(KuiCtx *ctx, KuiStr name, const KuiWindowConfig *cfg,
                             KuiValue *on_window, KuiValue *on_dismiss);
/* Asks the driver to resize a window to w x h logical px, or to give it
 * keyboard focus. Requests, not declarations: kui_window_declare's config is
 * read on the opening edge only, because the user owns a window's size once
 * it exists, so these are the only way an app moves a live window. They are
 * queued the way kui_reveal queues a scroll and come back out of your own
 * kui_take_window_command - KUI_CMD_SET_SIZE, carrying the size in
 * cmd.width/cmd.height, and KUI_CMD_FOCUS - for you to apply; a headless
 * host that never drains ignores them. window is the id events carry
 * (KuiEvent.window), KUI_WINDOW_MAIN for the launcher's. The size the window
 * actually becomes arrives as the ordinary resize event, and whether focus
 * was granted through kui_env_set's focused - neither is a reply here. */
void kui_set_window_size(KuiCtx *ctx, uint32_t window, float w, float h);
void kui_focus_window(KuiCtx *ctx, uint32_t window);
/* Fullscreen on display (-1=current). A driver may decline the request. */
void kui_set_window_fullscreen(KuiCtx *ctx, uint32_t window, bool enabled, int32_t display);
/* Keep context/state when hiding. */
void kui_set_window_visible(KuiCtx *ctx, uint32_t window, bool visible);
/* OS close hides while another window remains; application Quit still exits. */
void kui_set_window_close_hides(KuiCtx *ctx, uint32_t window, bool enabled);
/* Reports that window `id` was asked to go away: a press landed outside it
 * (KUI_DISMISS_OUTSIDE) or Escape reached it (KUI_DISMISS_ESCAPE). The app
 * gets the window's on_dismiss message (kui_window_declare_with) with
 * dismiss:{reason, id} in it through kui_poll_event, or nothing where it
 * declared none, and nothing closes - the same contract a modal node's dismissal has, one
 * level up: only the app can stop declaring the window, on the frame it
 * decides to. You report it because neither fact is the frame's: a press
 * outside a window lands in another surface, and a non-activating popup is
 * never the window the OS hands keys to. Nothing happens for a window that
 * is not open. */
void kui_window_dismissed(KuiCtx *ctx, uint32_t id, uint32_t reason);
/* Which window this context draws (what kui_env_set_window set;
 * KUI_WINDOW_MAIN until then). In a kui_run view callback: the window
 * being drawn. */
uint32_t kui_ctx_window(KuiCtx *ctx);
/* Its name: "main" for the launcher's, else the name it was declared
 * under. Borrowed until the next call on the same context. */
bool kui_ctx_window_name(KuiCtx *ctx, KuiStr *out);
/* You report that the OS closed window `id` (its close button, the window
 * manager). It stays closed while still declared, whatever only it declared
 * closes with it, and the app gets its last-declared on_window message
 * (kui_window_declare_with) with window:{phase:"closed", id} in it.
 * Nothing happens for KUI_WINDOW_MAIN or for a window already closed by
 * the diff. */
void kui_window_closed(KuiCtx *ctx, uint32_t id);
/* The pointer shape for where the pointer is now (KUI_CURSOR_*, 0 only on a
 * bad context): the `cursor` the topmost node under it declared, the
 * I-beam over text, the arrow otherwise; a captured drag holds the
 * dragged node's. A state, not a queue — read after each input dispatch
 * and each frame, and set the real cursor when the answer changes. */
uint32_t kui_cursor_shape(KuiCtx *ctx);
/* Declares this frame's window title (cleared each kui_frame_begin). */
void kui_window_title(KuiCtx *ctx, KuiStr title);
/* The title declared this frame, if any — diff and apply after
 * kui_frame_finish. The view is valid until the next kui_frame_begin. */
bool kui_window_title_get(KuiCtx *ctx, KuiStr *out);
/* Declares that this frame wants the window kept above every other app's
 * - a floating palette, a picture-in-picture player, a timer. Cleared each
 * kui_frame_begin like the title, but its default is false rather than
 * "leave as-is": a frame that stops calling this is what lowers the window
 * again, so a pin button is a toggle on the app's own state. A popup keeps
 * its own level whatever its owner declares. */
void kui_set_always_on_top(KuiCtx *ctx, bool on_top);
/* Whether the frame that just finished asked for the window on top - diff
 * against the level you applied and set it on change only:
 *
 *     bool want = kui_always_on_top_get(ctx);
 *     if (want != applied) { set_window_level(hwnd, want); applied = want; }
 *     kui_env_set_always_on_top(ctx, applied);
 *
 * False for a frame that never asked. */
bool kui_always_on_top_get(KuiCtx *ctx);
/* What you did about it, for views to read as env.window.always_on_top:
 * the level the window actually has, so a pin button draws the platform's
 * answer and not the app's guess (a window manager can refuse or drop it).
 * A host that never applies a level never calls this and reports false.
 * Its own setter rather than a seventh argument on kui_env_set_window for
 * the reason kui_env_set_assistive has one: additive, and off
 * KUI_ABI_VERSION. */
void kui_env_set_always_on_top(KuiCtx *ctx, bool always_on_top);
/* What is behind the window's transparent pixels, as kui_env_set_backdrop
 * takes it and Node and Lua read back as env.window.backdrop, named for
 * the effect: the window opaque (0, the default); see-through, the desktop
 * as it is; a live blur of what is behind it (macOS vibrancy, Windows 11
 * Acrylic, a Linux compositor's blur); or tinted with the desktop's
 * colour, steady rather than live (Windows 11 Mica, macOS's
 * window-background material, the wallpaper drawn by kui elsewhere). */
enum {
    KUI_BACKDROP_OPAQUE = 0,
    KUI_BACKDROP_TRANSPARENT = 1,
    KUI_BACKDROP_BLUR = 2,
    KUI_BACKDROP_TINTED = 3,
};
/* What your window actually has behind it, for views to read: a
 * KUI_BACKDROP_*, the answer and not the ask, so a view that paints a
 * translucent region paints it opaque where the platform gave none. A
 * host that makes its window translucent also clears each frame to
 * nothing rather than to the theme's bg. Never called, it is
 * KUI_BACKDROP_OPAQUE. Its own setter, as kui_env_set_always_on_top is:
 * additive, and off KUI_ABI_VERSION. An out-of-range code is ignored. */
void kui_env_set_backdrop(KuiCtx *ctx, uint32_t backdrop);
/* The window's backdrop as views read it, a KUI_BACKDROP_*: what
 * kui_env_set_backdrop set, and in a kui_run_with view callback what the
 * runner got for KuiRunConfig.backdrop - the answer and not the ask, so
 * KUI_BACKDROP_OPAQUE where the platform could give none, and the view
 * paints its translucent regions opaque. KUI_BACKDROP_OPAQUE on a bad
 * context. */
uint32_t kui_ctx_backdrop(KuiCtx *ctx);
/* Declares that this frame wants the keyboard to this window kept from
 * every other process while the window has it - macOS's Secure Keyboard
 * Entry, what a terminal turns on at a password prompt.
 * Cleared each kui_frame_begin, default false: a frame that stops calling
 * this is what turns it off. Under kui_run the runner owns the balance -
 * EnableSecureEventInput is process-wide and counted, and it holds one
 * count only while a window whose frame asked has the keyboard, giving it
 * back when that window loses the keyboard, closes or stops asking, and at
 * exit. Nothing on Windows or Linux, which have no such switch. */
void kui_set_secure_input(KuiCtx *ctx, bool on);
/* Whether the frame that just finished asked for it - for a host with its
 * own window, which makes the call itself while that window is key and
 * balances every enable with one disable. False for a frame that never
 * asked. */
bool kui_secure_input_get(KuiCtx *ctx);
/* Which Option keys act as Alt in this window on macOS.
 * On a Mac, Option composes: option-m types a mu, and option-u, -e, -i, -n
 * and -` are dead keys that start an accent and wait for the next key, so
 * the press never reaches you as a key and a binding on Alt-u never fires.
 * An Option key named here is Alt instead: it composes nothing, types
 * nothing, and a key under it arrives as the layout's unmodified key with
 * KUI_KMOD_ALT. LEFT or RIGHT leaves the other side composing; NONE, the
 * default, is the Mac's own behaviour. Cleared each kui_frame_begin like
 * kui_set_always_on_top: a frame that stops calling this gives the Option
 * keys back to the layout. Any other number is NONE. Under kui_run the
 * runner applies it to the window on change. Nothing on Windows or Linux,
 * whose Alt composes nothing. New functions, ABI unchanged. */
#define KUI_OPTION_AS_ALT_NONE 0u
#define KUI_OPTION_AS_ALT_LEFT 1u
#define KUI_OPTION_AS_ALT_RIGHT 2u
#define KUI_OPTION_AS_ALT_BOTH 3u
void kui_set_option_as_alt(KuiCtx *ctx, uint32_t option_as_alt);
/* What the frame that just finished asked for (a KUI_OPTION_AS_ALT_*) -
 * for a host with its own window, which applies it on change (on macOS,
 * winit's set_option_as_alt; NSEvent's charactersIgnoringModifiers for the
 * named side's Option, where a host reads its own events). NONE for a
 * frame that never asked. */
uint32_t kui_option_as_alt_get(KuiCtx *ctx);
/* Declares that this window takes the keyboard as keys, with the
 * platform's input method off: no composition and no candidate window,
 * and on a Mac no dead key waiting for the next and no press-and-hold - an input
 * method too, so a held letter repeats instead of opening the accent
 * picker, whatever the user's ApplePressAndHoldEnabled says. A key's text
 * is still the layout's character. What a modal editor's normal mode
 * wants; its insert mode stops calling this and gets them back. Cleared
 * each kui_frame_begin like kui_set_always_on_top. Under kui_run the
 * runner applies it to the window on change, and a composition in
 * progress ends without a commit (an empty preedit). On Windows and Linux
 * the window's IME is disabled the same way, and only that: their dead
 * keys are the layout's and still compose. New functions, ABI
 * unchanged. */
void kui_set_ime_off(KuiCtx *ctx, bool off);
/* Whether the frame that just finished asked for it - for a host with its
 * own window, which applies it on change (winit's set_ime_allowed; on
 * macOS, not calling interpretKeyEvents: where a host reads its own
 * events). False for a frame that never asked. */
bool kui_ime_off_get(KuiCtx *ctx);

/* -- Spec helpers -------------------------------------------------------- */
/* Fills spec->float_* from a preset name — the same four the JSX and Lua
 * `float` props take ("parent", "viewport", "below", "above"), resolved by
 * the same function in kui-core, so "below" cannot mean one thing here and
 * another there. Returns false and leaves the spec alone for an unknown
 * name. The fields stay writable, so a preset is a starting point:
 *
 *     KuiSpec s = {0};
 *     kui_spec_float_preset(&s, KUI_STR("below"));
 *     s.float_dy = 12.0f;  // same attachment, a wider gap
 */
bool kui_spec_float_preset(KuiSpec *spec, KuiStr name);

/* -- Frame building ------------------------------------------------------ */
/* w/h are logical pixels. A frame begun at a different size or scale than
 * the last one posts the root's on_resize message (KuiWindowEvents) with
 * resize:{width, height, scale} in it, polled after kui_frame_finish like
 * any other; a root that declares none hears nothing. */
void kui_frame_begin(KuiCtx *ctx, float w, float h, float scale);
void kui_root(KuiCtx *ctx, const KuiSpec *spec);
/* kui_root, and the messages the events about this window arrive as
 * (KuiWindowEvents, borrowed while the call runs; NULL for none). The
 * group is declared each frame like the rest of the root: the one in force
 * is what the last finished frame declared, so a frame that calls plain
 * kui_root stops hearing them. A NULL spec leaves the root as the frame
 * began it and declares the group alone, for a host that never configures
 * its root. A new function of ABI 33; KuiSpec does not grow. */
void kui_root_with(KuiCtx *ctx, const KuiSpec *spec, const KuiWindowEvents *events);
/* on_click may be NULL; consumed when given. Returns the node key. */
uint64_t kui_open(KuiCtx *ctx, const KuiSpec *spec, KuiValue *on_click);
uint64_t kui_open_keyed(KuiCtx *ctx, KuiStr label, const KuiSpec *spec, KuiValue *on_click);
/* The same node under a data *index* rather than a name: the key auto-keying
 * would have given the i-th child, given to this one wherever it sits. What
 * a virtualised list is for - a view that builds rows 900..930 of ten
 * thousand opens each with its own row number, so a row keeps its hover,
 * focus, edit buffer and tweens as the built range slides over it, and a
 * list that builds every row agrees with one that builds a screenful.
 * Indices and names are separate namespaces, so a spacer keyed "lead" cannot
 * collide with row 0. Added after ABI 11 as a new symbol: no struct moved,
 * so a binary built against ABI 11 keeps working unrecompiled. */
uint64_t kui_open_indexed(KuiCtx *ctx, uint64_t index, const KuiSpec *spec, KuiValue *on_click);
/* How many indexed rows the open node's virtual list has, built or not
 * (`rowCount`): what Select All inside a `selectable` virtual list spans,
 * since the rows the frame built are all the core can see. Called inside the list's container, after its kui_open_*. The copy
 * that follows is a selectionrange ask whose `to` byte is past the last
 * row's length when that row was not built - cut it to the row. A new
 * symbol, so KUI_ABI_VERSION stays 15. */
void kui_row_count(KuiCtx *ctx, uint64_t rows);
/* A virtual list of `rows` rows `row_h` logical px tall, built a screenful
 * at a time (backlog F280): uniform_list, which Rust, Lua and JSX take with
 * a row callback, in two halves around a loop of your own.
 * kui_list_begin opens the container (`spec` made a scrolling column with
 * no gap: put the spacing inside row_h, as a row that pads itself),
 * declares kui_row_count and the spacer above the view, and writes the
 * rows to build to *first .. *last (end exclusive, by data index): what
 * the last frame's geometry shows plus two each side. kui_list_row opens
 * one, kui_open_indexed with the spec made the stride tall (and as wide as
 * the list where its width is fit), so a row keeps its hover, focus and
 * edit buffer as the list scrolls; close it with kui_close. kui_list_end
 * declares the spacer below and closes the list. The first frame, laid out
 * nowhere yet, builds a screenful and asks for the frame that slices by
 * its geometry. kui_list_begin returns the container's key, for
 * kui_set_scroll (0, i * row_h puts row i at the top: a row nobody built
 * cannot be revealed). KUI_LIST and KUI_LIST_ROW are the scoped forms:
 *
 *   uint64_t first, last;
 *   KUI_LIST(ui, "log", n, 28, &first, &last, .width = {KUI_GROW, 1}, .height = {KUI_GROW, 1}) {
 *       for (uint64_t i = first; i < last; i++)
 *           KUI_LIST_ROW(ui, i, kui_msg_int("row", "row", i), .pad_l = 6, .hover_bg = hover) {
 *               kui_text(ui, KUI_STR(lines[i]), &body);
 *           }
 *   }
 */
uint64_t kui_list_begin(KuiCtx *ctx, KuiStr label, const KuiSpec *spec, uint64_t rows, float row_h,
                        uint64_t *first, uint64_t *last);
uint64_t kui_list_row(KuiCtx *ctx, uint64_t index, const KuiSpec *spec, KuiValue *on_click);
void kui_list_end(KuiCtx *ctx);
/* -- Extensions: loading one from C --------------------------- */

/* Load the extension at `path` into this context, under `namespace` - the
 * word that fronts every component name it provides ("namespace/panel"). A `.lua`
 * file, or a directory holding init.lua, loads as a Lua extension; anything
 * else as a C shared library (ADR 0059). An empty `namespace` takes the
 * extension's own name: a plugin's kui_ext_name, a script's file name.
 *
 * False on any refusal, with the reason readable until the next call
 * through kui_ctx_extension_error: the library will not load, it declares
 * no kui_ext_abi or one this build does not implement, it has no
 * kui_ext_view, the script fails to load or run, or the namespace is empty
 * or already another extension's.
 *
 * The context owns it from here and unloads it in kui_ctx_free, after the
 * plugin's own kui_ext_free. Load before the first frame: origins are
 * positions in the list, so one added later renumbers what follows it.
 *
 * It must be a context of your own. One that borrows a frame - the ctx a
 * kui_run_with view callback is handed, or a plugin's kui_ext_view - fills
 * its slots from the list one level up and is gone at the end of the call,
 * so this refuses it and says so rather than loading a plugin that would
 * never be asked to draw.
 *
 * The plugin's code runs in your process, on your thread, on your frame.
 * Loading it is trusting it exactly as much as linking it would be. */
bool kui_ctx_add_extension(KuiCtx *ctx, KuiStr namespace_, KuiStr path);
/* Why the last add, share or contribution update failed. False (out untouched)
 * when it succeeded or none has run. Borrowed until the next call. */
bool kui_ctx_extension_error(KuiCtx *ctx, KuiStr *out);
/* How many are loaded. Their origins are 1..=n in the order added; an
 * event's origin of 0 is your own nodes. */
uint32_t kui_ctx_extension_count(KuiCtx *ctx);
/* The namespace the extension at `origin` was loaded under - what turns an
 * event's origin back into the name you chose. False (out untouched) for 0
 * or an origin nothing is loaded at. Borrowed until the next call. */
bool kui_ctx_extension_namespace(KuiCtx *ctx, uint16_t origin, KuiStr *out);
/* Draggable container: press-drag emits "drag" events, the on_drag
 * message with drag:{phase="start"|"move"|"end", x, y, dx, dy, parent} in
 * it (a NULL on_drag: {drag:{...}} alone). dx/dy are the displacement from
 * the press point in every phase - start is zero, a move is how far the
 * pointer is from where it pressed, end is the whole distance - so a handler
 * sets value = start + dx rather than summing, and can commit from end
 * alone; nothing is lost under the click slop. A drag past the slop (3 px
 * from the press) suppresses on_click. on_click/on_drag are nullable and
 * consumed. */
uint64_t kui_open_draggable(KuiCtx *ctx, KuiStr label, const KuiSpec *spec,
                            KuiValue *on_click, KuiValue *on_drag);
/* The general container: every message prop at once, each nullable and
 * consumed. NULL means absent (a NULL on_drag here does NOT make the node
 * draggable, unlike kui_open_draggable). A non-NULL on_key makes the node a
 * key sink: focus it with kui_set_key_focus and every press arrives as
 * the on_key message with key:{phase="down", code, ctrl, alt, shift,
 * super, text, repeat} in it - releases too, with phase="up", when
 * KuiSpec.key_up is set; text, preedit and select events come in the same
 * message, KuiEvent.event telling them apart. A non-NULL on_hover makes
 * the pointer entering/leaving emit the on_hover message with
 * hover:{phase="enter"|"leave", by="pointer"|"content"} in it — for hover-dependent layout;
 * plain hover colors belong in KuiSpec.hover_bg / pressed_bg. A message
 * of kui_value_null() keeps the behaviour, and its events carry the field
 * alone ({key:{...}}); a string or number message arrives as
 * {tag: msg, key:{...}}.
 * Layout events come from KuiSpec.on_layout, not an argument. */
uint64_t kui_open_with(KuiCtx *ctx, KuiStr label, const KuiSpec *spec,
                       KuiValue *on_click, KuiValue *on_drag, KuiValue *on_key,
                       KuiValue *on_hover);
/* -- Keyboard focus ------------ */
/* One focus for every node: editors, on_key sinks, on_click nodes, the
 * control roles and `focusable` boxes are Tab stops in tree order; Enter
 * and Space press the focused control, the arrows move a focused slider
 * (its on_change), a key sink keeps every key (Tab
 * included) and hands focus on with kui_focus_next. Keyboard focus draws a
 * ring (or the node's focus_bg); a click's does not. */
/* Declares key focused this frame (0 blurs at once). Edge-triggered: the
 * node takes focus on the first frame it is declared, and a declaration
 * repeated every frame does not clobber a Tab press or a click. */
void kui_set_key_focus(KuiCtx *ctx, uint64_t key);
/* Moves focus to key now (0 blurs). */
void kui_focus(KuiCtx *ctx, uint64_t key);
/* The key of the node opened under the key label `label` - the name the
 * view gave it, not the accessible name a reader hears, which
 * kui_key_named looks up - in the last finished frame (from
 * inside a view callback: this frame so far, then the last one); 0 for a
 * label no node declared. Keys hash the path from the root, through the
 * auto-keyed ancestors a host cannot spell, so a node no event has come
 * from is named this way: kui_focus(ctx, kui_key_of(ctx, KUI_STR("note"))).
 * Labels are unique among siblings, not across the tree: two nodes on one
 * label under different parents resolve to the first in tree order, with an
 * "ambiguous-key" warning (kui_take_warnings). A plugin asking from inside
 * a fill is answered from the nodes that fill opened and no one else's -
 * not even its own other instances'; the host from its own first, and
 * everyone's when it opened none. */
uint64_t kui_key_of(KuiCtx *ctx, KuiStr label);
/* The reverse of kui_key_of: the label `key` was opened under, in the frame
 * being built so far and then the last finished one. False for an
 * auto-keyed node or a key no frame declared; *out is borrowed until the
 * next kui_label_of call. The label is the local one, so in a list two rows
 * under different parents answer the same. */
bool kui_label_of(KuiCtx *ctx, uint64_t key, KuiStr *out);
/* The key of the first node in the last finished frame whose accessible
 * name is `name` — its `label` row, else its own text, else a control's
 * derived name — so a test presses "the button named Like" as a reader
 * would. Not kui_key_of's key label, which a reader never hears. 0 when no
 * node has it; two raise an "ambiguous-name" warning. */
uint64_t kui_key_named(KuiCtx *ctx, KuiStr name);
/* What Tab (forward) / Shift-Tab does: the next / previous focusable node,
 * wrapping. */
void kui_focus_next(KuiCtx *ctx, bool forward);
/* The focused node's key, 0 for none; and whether the focus shows (it got
 * there by keyboard or assistive technology, not a click). */
uint64_t kui_focused(KuiCtx *ctx);
bool kui_focus_visible(KuiCtx *ctx);
/* Whether the window's "Tab moves focus" toggle is on: a MULTILINE editor
 * whose Tab would type walks the focus ring instead. Ctrl+M flips it in
 * such an editor (Ctrl+Shift+M on macOS); what a status label reads. */
bool kui_tab_moves_focus(KuiCtx *ctx);
/* Sets the appearance the caller's `dark` / `light` conditions read in
 * place of the palette's (backlog C113): a KUI_APPEARANCE_*, UNKNOWN (0)
 * giving the palette's back. Per origin, kept until set again. ABI 39. */
void kui_set_rules_appearance(KuiCtx *ctx, uint32_t appearance);
/* The platforms kui_platform answers with; 0 is a bad context. */
enum {
    KUI_PLATFORM_MACOS = 1,
    KUI_PLATFORM_WINDOWS = 2,
    KUI_PLATFORM_LINUX = 3,
    KUI_PLATFORM_OTHER = 4,
};
/* The platform the host supplied, a KUI_PLATFORM_* (backlog C116):
 * the fact a `when` entry's `platform`
 * condition reads, so a view that follows a platform's convention in C and
 * a rule that follows it agree. 0 on a bad context. ABI 39. */
uint32_t kui_platform(KuiCtx *ctx);
/* The caret's blink. kui_caret_visible is the phase - true
 * draws it - which a custom editor reads in its view to skip its caret
 * node on the off phase, keeping the `caret` row on its KUI_ROLE_LINE
 * either way. Under kui_run the runner's clock sets it, while a focused
 * editor or such a line has a caret, and parks it hidden while the window
 * has no keyboard. A host driving its own window runs the clock itself:
 * armed while kui_has_caret, toggling kui_set_caret_visible each half
 * period, re-armed solid whenever kui_caret_stamp changes (the caret
 * moved, or focus did). Headless the phase stays true. */
bool kui_caret_visible(KuiCtx *ctx);
void kui_set_caret_visible(KuiCtx *ctx, bool visible);
bool kui_has_caret(KuiCtx *ctx);
uint64_t kui_caret_stamp(KuiCtx *ctx);
/* Enters the focus region key names - a node declared with focus_region -
 * or the main ring for 0: focus lands on
 * what that ring last held if the node is still there, else its
 * initial_focus, else its first stop, and shows. Deferred to the end of
 * the frame being built, like kui_focus_next from a view: call it from the
 * view callback after kui_open on the region (the frame that toggles a dock
 * on may enter it), or between frames to land on the next one. A key the
 * frame does not declare as a region raises "focus-region-without-node"
 * (kui_take_warnings) and moves nothing. */
void kui_focus_region(KuiCtx *ctx, uint64_t key);
/* The focus region in effect - the node whose ring Tab walks - or 0 for
 * the main ring. What a chord that toggles between a dock and the app
 * reads to know which way it is going. */
uint64_t kui_region(KuiCtx *ctx);
/* Focuses item `index` of the list, table or other composite `key` names
 * (backlog C125): the item opened with that data index (kui_open_indexed)
 * - a row a windowed composite (kui_row_count) did not build is scrolled
 * to and landed on the frame that builds it, an index past the count
 * being the last row - else, where items carry no index, the item at that
 * place; a table's row lands on its first live cell. Deferred to the end
 * of the frame being built, like kui_focus_region. Nothing for a key that
 * names no composite, or an index with no live item. A composite's
 * focused item that vanishes hands focus to the item now at its place on
 * its own; this is for naming one. */
void kui_focus_item(KuiCtx *ctx, uint64_t key, uint64_t index);
/* -- Scrolling ------------------------------------------------------------ */
/* Scroll offsets are retained per node key and clamped by each layout to
 * that frame's overflow. The wheel, the scrollbars, Tab and the caret move
 * them from inside; these move them from outside. */
/* Scrolls whatever contains key so the node shows — what Tab does to the
 * control it lands on, asked for by name. Already-visible nodes stay put.
 * The request resolves at the next kui_frame_finish, against the frame it
 * lays out: the one being built when called from inside a view callback,
 * the one after it otherwise (a frame is requested, so one comes). That is
 * what lets a view reveal a row it is declaring for the first time. If that
 * frame does not declare key, or nothing above it scrolls, it is a no-op —
 * the request is spent, not kept for a later frame. Last reveal before a
 * frame wins. */
void kui_reveal(KuiCtx *ctx, uint64_t key);
/* Sets a scroll container's offset the way the wheel would (positive =
 * content moved up / left); the next frame's layout clamps it, so 0,0 is
 * "jump to the top" and a huge y is "jump to the end" without knowing the
 * content height. Harmless for a key that never scrolls. */
void kui_set_scroll(KuiCtx *ctx, uint64_t key, float x, float y);
/* Moves a scroll container by the content that moved under it, on y: drawn
 * for where its content is drawn (and an eased leg's start), target for the
 * offset, with no ease asked or ended and no frame asked for. A variable-
 * height list's correction when the rows it measured came out another
 * height than their estimate, so the row under the pointer stays put. Call
 * it from the view, before kui_frame_finish. */
void kui_shift_scroll(KuiCtx *ctx, uint64_t key, float drawn, float target);
/* Scrolls the container `key` for a drag the host holds with the pointer at
 * x,y, when the pointer is in the edge zone inside the rect rx,ry,rw,rh
 * (usually the container's own, from kui_scroll_geometry) or past it, by
 * kui_edge_scroll_feel: at once, not eased, faster the deeper and the longer
 * it is held, and fully deep when pinned against the window's edge. True
 * when it moved, writing how far to dx,dy (positive toward later content;
 * either may be NULL) and asking for the next frame, so a pointer held
 * still goes on scrolling; false out of the zones, at the container's end
 * that way, or for a key that is no scroll container. Call it once a frame
 * while the drag is held and place the drag's live end under the pointer
 * after; not before the drag has left its press's click slop. kui's own
 * caret drag and drag-select scroll by the same feel on their own. */
bool kui_edge_scroll(KuiCtx *ctx, uint64_t key, float x, float y, float rx, float ry,
                     float rw, float rh, float *dx, float *dy);
/* Reads it back as the last layout clamped it — the number to persist and
 * restore. 0,0 for a node that never scrolled; either pointer may be NULL. */
void kui_scroll_offset(KuiCtx *ctx, uint64_t key, float *x, float *y);
/* [out] The rect a node was laid out at (kui_layout_of): logical px in
 * viewport coordinates - the `layout` event's numbers without the event. */
typedef struct KuiLayoutRect {
    uint32_t size; /* = sizeof(KuiLayoutRect) in, bytes filled out */
    float x, y, w, h;
} KuiLayoutRect;
#define KUI_LAYOUT_RECT_INIT ((KuiLayoutRect){ .size = sizeof(KuiLayoutRect) })
/* The rect the last frame laid `key` out at, for a node that declared
 * track_layout or on_layout. Read the retained rect during
 * the next build with no event. False for any other key, a bad context, a
 * NULL out or a short reservation; with diagnostics on, a key whose node
 * declares neither raises `layout-of-without-handler` (kui_nodes after
 * kui_set_inspect has every node's rect). Read during a build it describes
 * the previous frame, like kui_scroll_geometry. */
bool kui_layout_of(KuiCtx *ctx, uint64_t key, KuiLayoutRect *out);
/* Where the pointer is over `key`, as of the last frame (backlog C119): x, y
 * its place from the node's top-left (through any turn the node is drawn
 * under), w, h the node's size - over it while 0 <= x < w and 0 <= y < h.
 * False while the pointer is outside the window, for a node the last frame
 * gave neither a hit region (hoverable, on_hover, anything that takes the
 * pointer) nor a retained rect, a bad context, a NULL out or a short
 * reservation. A pointer move is a frame, so a view that follows the
 * pointer (a chart's crosshair) reads it each frame it is drawn. */
bool kui_pointer_in(KuiCtx *ctx, uint64_t key, KuiLayoutRect *out);
/* Everything the last layout resolved for a container: its box, its content
 * size and that offset. False (leaving out untouched) for a key no layout
 * has resolved as a scroll container.
 *
 * This is what makes a long list affordable. The core builds every child a
 * view declares, so ten thousand rows cost ten thousand rows; a view that
 * knows h and offset_y declares the rows that fit plus two spacers holding
 * the space of the rest, and pays for a screenful. Read while building, it
 * describes the previous frame - so a resize slices one frame late, and a
 * row or two of overscan at each end covers it. */
bool kui_scroll_geometry(KuiCtx *ctx, uint64_t key, KuiScrollGeometry *out);
/* -- Fonts ---------------------------------------------------------------- */
/* Registers a font from file bytes (TTF/OTF/TTC, copied); returns a handle
 * for KuiTextStyle.font, 0 when the data holds no usable face. */
uint64_t kui_font_add(KuiCtx *ctx, const uint8_t *data, size_t len);
/* The handle for a font family by name ("Menlo") — installed, or loaded with
 * the two calls below; 0 when none matches. Idempotent per family. */
uint64_t kui_font_add_system(KuiCtx *ctx, KuiStr name);
/* The family names kui_font_add_system can take - every face this context
 * knows, installed or loaded, sorted - written into `out` up to `cap` and
 * the total returned, so a short array can be resized and the call
 * repeated (NULL `out` asks for the count alone). Strings are borrowed
 * until the next kui_font_families on the context. */
size_t kui_font_families(KuiCtx *ctx, KuiStr *out, size_t cap);
/* [out[]] One family kui_font_families names, with what the font database
 * read off its faces. `family` and `weights` are borrowed
 * until the next kui_system_fonts on the context. */
typedef struct KuiSystemFont {
    KuiStr family;           /* the name kui_font_add_system takes */
    const uint16_t *weights; /* 400 regular, 700 bold; sorted, each once */
    uint32_t weight_count;
    uint32_t monospaced;     /* 1: every face says it is fixed-pitch */
    uint32_t italic;         /* 1: it has an italic or an oblique face */
} KuiSystemFont;
/* The families kui_font_families names, in its order, each with what its
 * faces say they are: monospaced, the weights, an italic - so a font
 * picker can put the monospaced ones first without loading a file or
 * shaping a glyph to measure them. Written into `out` up to `cap` and the
 * total returned, as kui_font_families does (NULL `out` asks for the
 * count alone). */
size_t kui_system_fonts(KuiCtx *ctx, KuiSystemFont *out, size_t cap);
/* Registers a font file by path (memory-mapped); 0 on failure. */
uint64_t kui_font_load_file(KuiCtx *ctx, KuiStr path);
/* Loads every font file under a folder (recursively) for kui_font_add_system;
 * returns the number of faces added. */
size_t kui_font_load_dir(KuiCtx *ctx, KuiStr dir);
/* As above, also returns this load's sorted, unique primary family names
 * in *families. Free the list with kui_value_free. NULL when no faces
 * load. Pass NULL for families if only the face count is needed. */
size_t kui_font_load_dir_with_families(KuiCtx *ctx, KuiStr dir, KuiValue **families);
/* Scans the system's fonts again - kui scans them once a process - so a font
 * installed while the app runs is found; returns how many faces came and
 * went, 0 when nothing did, and a change raises a `fonts` event on each
 * window's next frame. kui_run rescans itself when macOS or Windows says
 * the set changed. Tens of milliseconds: not a per-frame call. */
size_t kui_font_reload_system(KuiCtx *ctx);
/* The families asked, in order, for a character the text's own family has
 * no glyph for, before the platform's fallback list: `len` font handles at
 * `ids`, none (NULL or 0) for the platform's list alone. On macOS the
 * platform's first choice is the system's proportional face, so an editor
 * names its icon face, the face it ships and a monospaced one. A handle
 * that names no font is left out. KUI_FONT_MONO text asks them straight
 * after its own face, ahead of the machine's other monospaced faces. A new
 * list shapes every text again; the same list twice is nothing. */
void kui_font_set_fallback(KuiCtx *ctx, const uint64_t *ids, size_t len);
/* Forgets a font; styles still naming it shape as sans. */
void kui_font_remove(KuiCtx *ctx, uint64_t id);
/* -- Images --------------------------------------------------------------- */
/* Registers a w*h RGBA image (pixels copied); returns a handle, 0 on
 * failure. Handles are stable until kui_image_remove. */
uint64_t kui_image_add(KuiCtx *ctx, uint32_t w, uint32_t h, const uint8_t *rgba);

/* Canvas drawings. Free every non-NULL new result once, even after a
 * failed finish. Commands copy their inputs. Finish validates the complete
 * drawing and seals it for reuse. A canvas retains the finished layers in
 * order. The array is borrowed only for the call. Coordinates are local
 * logical pixels, colours 0xRRGGBBAA, crops in sheet texels. */
typedef struct KuiDrawing KuiDrawing;
typedef struct KuiSpriteBuffer KuiSpriteBuffer;
typedef struct KuiVertexShader KuiVertexShader;
KuiDrawing *kui_drawing_new(void);
bool kui_draw_rect(KuiDrawing *drawing, float x, float y, float w, float h, uint32_t rgba, float radius);
bool kui_draw_segment(KuiDrawing *drawing, float x, float y, float u, float v, float width, uint32_t rgba);
bool kui_draw_sprite(KuiDrawing *drawing, uint64_t image, uint32_t sx, uint32_t sy, uint32_t sw, uint32_t sh, float x, float y, float w, float h);
/* Lengths count floats. Frames are sx,sy,sw,sh,w,h. Items are zero-based frame,x,y. */
bool kui_draw_sprites(KuiDrawing *drawing, uint64_t image, const float *frames, size_t frames_len, const float *items, size_t items_len);
KuiSpriteBuffer *kui_sprite_buffer_new(const float *frames, size_t frames_len, const float *items, size_t items_len);
/* Both constructors return NULL for invalid WGSL. Check before drawing.
 * compile also writes an owned string value on failure or NULL on success
 * when error is supplied. Read with kui_value_as_str and free with kui_value_free. */
KuiVertexShader *kui_vertex_shader_new(KuiStr wgsl);
KuiVertexShader *kui_vertex_shader_compile(KuiStr wgsl, KuiValue **error);
/* The wgpu renderer draws persistent buffers. NULL shader preserves placement.
 * Pass up to 16 finite numbers, zero-filled if omitted. */
bool kui_draw_buffer(KuiDrawing *drawing, uint64_t image, const KuiSpriteBuffer *buffer, const KuiVertexShader *shader, const float *params, size_t count);
bool kui_drawing_finish(KuiDrawing *drawing);
bool kui_canvas(KuiCtx *ctx, KuiStr key, KuiDrawing **layers, size_t count, const KuiSpec *spec);
/* Like kui_canvas, consuming all four messages even on failure, as kui_open_with does. */
bool kui_canvas_with(KuiCtx *ctx, KuiStr key, KuiDrawing **layers, size_t count, const KuiSpec *spec,
                     KuiValue *on_click, KuiValue *on_drag, KuiValue *on_key, KuiValue *on_hover);
void kui_drawing_free(KuiDrawing *drawing);
void kui_sprite_buffer_free(KuiSpriteBuffer *buffer);
void kui_vertex_shader_free(KuiVertexShader *shader);
void kui_image_remove(KuiCtx *ctx, uint64_t id);
/* Replaces an image's pixels in place (copied): the handle is unchanged, so
 * every node showing it draws the new pixels next frame; w/h may differ
 * from the registration. From the first update on the image is drawn from
 * a texture of its own, as a KUI_QUAD_TEXTURE quad - a video frame, a
 * camera, a plot the host rasterised itself. A dead or foreign handle warns
 * `foreign-resource` and changes nothing. */
void kui_image_update(KuiCtx *ctx, uint64_t id, uint32_t w, uint32_t h,
                      const uint8_t *rgba);
/* The pixels behind an image handle, for a host that renders the draw list
 * itself and meets a KUI_QUAD_TEXTURE quad: writes w, h and rgba (w*h*4
 * bytes) and returns true when the handle is live here. The bytes are
 * borrowed and valid until the next call of this function. */
bool kui_image_pixels(KuiCtx *ctx, uint64_t id, uint32_t *w, uint32_t *h,
                      const uint8_t **rgba);
/* -- Fragments ------------------------------------------------------------ */
/* Registers a WGSL fragment function for kui_fragment; returns a handle, 0
 * when the source does not compile (with a "fragment-rejected" warning
 * carrying the compiler's message in the app's own line numbers). The app
 * writes one function:
 *
 *   fn fragment(in: FragmentIn, params: array<vec4<f32>, 4>) -> vec4<f32>
 *
 * and the core wraps it in the prelude and epilogue that give it the node's
 * rounded box, the inherited clip, the group opacity and the blend.
 * Idempotent by source: the same text gets the same handle without being
 * validated twice. */
uint64_t kui_fragment_add(KuiCtx *ctx, KuiStr wgsl);
void kui_fragment_remove(KuiCtx *ctx, uint64_t id);
/* The whole WGSL module behind a handle - the app's source between the
 * core's prelude and epilogue - which is what a renderer compiles. Writes
 * a borrowed pointer valid until the next call; false when the handle is
 * not live here. */
bool kui_fragment_source(KuiCtx *ctx, uint64_t id, KuiStr *out);
/* -- Sounds --------------------------------------------------------------- */
/* Registers a sound from its encoded file bytes (wav/ogg/mp3/flac, copied);
 * returns a handle for KuiSpec.click_sound / hover_sound, kui_audio and
 * kui_play; 0 when empty. */
uint64_t kui_sound_add(KuiCtx *ctx, const uint8_t *data, size_t len);
void kui_sound_remove(KuiCtx *ctx, uint64_t id);
/* Starts a playback; returns its id. opts may be NULL (defaults). A non-NULL
 * tag (consumed) is the message a "sound" event arrives as when the
 * playback finishes on its own (never when stopped): the message with
 * sound:{phase="ended", playback} in it, {sound:{...}} for a null one. */
uint64_t kui_play(KuiCtx *ctx, uint64_t sound, const KuiPlay *opts, KuiValue *tag);
void kui_stop(KuiCtx *ctx, uint64_t playback, float fade_ms);
void kui_set_volume(KuiCtx *ctx, uint64_t playback, float volume, float tween_ms);
void kui_pause(KuiCtx *ctx, uint64_t playback, float fade_ms);
void kui_resume(KuiCtx *ctx, uint64_t playback, float fade_ms);
void kui_set_master_volume(KuiCtx *ctx, float volume, float tween_ms);
/* An audio node: a playback retained by key while the frame declares it
 * (present = playing, once or looped; gone = stopped; volume/paused apply
 * live; a changed src restarts). Draws nothing. Empty label = a key from the
 * tree position. tag (nullable, consumed) is the message the ended event
 * arrives as, sound:{...} in it. Returns the node key the event carries. */
uint64_t kui_audio(KuiCtx *ctx, KuiStr label, const KuiAudio *spec, KuiValue *tag);
/* Only for hosts with their own audio device (kui_run needs neither): drains
 * queued commands into out (up to cap; the rest are dropped), returns the
 * count; report a playback that finished on its own with kui_audio_ended so
 * a tagged one becomes a sound event. */
size_t kui_take_audio_commands(KuiCtx *ctx, KuiAudioCommand *out, size_t cap);
void kui_audio_ended(KuiCtx *ctx, uint64_t playback);
/* The other two answers such a host owes, so its warnings
 * match the runner's: a KUI_AUDIO_STOP it drained that landed on a
 * playback still running, `at` seconds in - a one-shot audio node that
 * went away without `finish` is named in a "truncated-playback" warning,
 * any other stop reports nothing; and a KUI_AUDIO_PLAY its device refused
 * (voices all held, a sound that failed to decode) - the node that asked
 * is named in a "playback-refused" warning and a tagged playback, which
 * can now never end, gets a sound event with phase "refused" instead. */
void kui_audio_truncated(KuiCtx *ctx, uint64_t playback, double at);
void kui_audio_refused(KuiCtx *ctx, uint64_t playback);
/* An image node. Fit sizing = the image's pixel size as logical px; a Fit
 * height against a resolved width keeps the aspect; radius rounds corners. */
void kui_image(KuiCtx *ctx, uint64_t id, const KuiSpec *spec);
/* kui_image with its two rows:
 * `sampling` is KUI_SAMPLING_* and `fit` KUI_FIT_*; 0 for either is the
 * default kui_image gives. The box - its layout, hit region and access
 * rect - is the same in every mode; only what is painted inside it moves. */
void kui_image_with(KuiCtx *ctx, uint64_t id, uint32_t sampling, uint32_t fit,
                    const KuiSpec *spec);
/* A box the registered WGSL `id` paints (kui_fragment_add). An ordinary node
 * otherwise: it lays out, rounds, clips, fades and takes input like a box.
 * It has NO intrinsic size, so spec must give it one. `params` is up to
 * sixteen floats, zero-padded; more are dropped with a
 * "fragment-params-truncated" warning. `params` may be NULL when count is 0,
 * and spec may be NULL. */
void kui_fragment(KuiCtx *ctx, uint64_t id, const float *params, size_t count,
                  const KuiSpec *spec);
/* kui_fragment as a parent: its children paint over it. Balance with
 * kui_close. An empty label is the unkeyed form. */
void kui_fragment_open(KuiCtx *ctx, KuiStr label, uint64_t id,
                       const float *params, size_t count, const KuiSpec *spec);
/* kui_fragment reading `image` - a handle from kui_image_add, 0 for none -
 * through the prelude's kui_sample(uv) / kui_sample_nearest(uv), with the
 * texel rect in FragmentIn::image. A
 * waveform, a heatmap, an image effect: the image is data the function
 * reads. An image that is not live draws nothing, as a dead `id` does.
 * label keys the node (empty = a key from the tree position). */
void kui_fragment_with(KuiCtx *ctx, KuiStr label, uint64_t id, uint64_t image,
                       const float *params, size_t count, const KuiSpec *spec);
/* kui_fragment_with as a parent: its children paint over it. Balance with
 * kui_close. */
void kui_fragment_open_with(KuiCtx *ctx, KuiStr label, uint64_t id,
                            uint64_t image, const float *params, size_t count,
                            const KuiSpec *spec);
/* A round-capped stroke from (x0, y0) to (x1, y1), in the parent's box
 * space. Never in layout: the node is a float
 * sized to the stroke's bounding box, so spec's sizing, padding and alignment
 * are ignored; what it keeps is transition/enter/exit (the colour eases),
 * opacity, on_layout (the bounding box), a label/role, and a declared float
 * anchor (KUI_FLOAT_VIEWPORT reads the points in viewport space). width is the
 * stroke width in logical px (<= 0: 1); color 0xRRGGBBAA (0: the default
 * foreground). spec may be NULL. For a stroke that takes input use
 * kui_polyline, which takes the payloads. */
void kui_line(KuiCtx *ctx, float x0, float y0, float x1, float y1, float width,
              uint32_t color, const KuiSpec *spec);
/* The same through `count` points (xy: x0, y0, x1, y1, ...; fewer than two draw
 * nothing): a polyline, or with `curve` a smooth curve through the points,
 * flattened in the core. Consecutive pieces overlap at their round caps.
 * label keys the node (empty = a key from the tree position) so a stroke can
 * transition or exit; kui_line is auto-keyed and takes no payloads. The
 * three payloads are taken as kui_open_with takes them: a stroke with one
 * is hit by its SHAPE - a press
 * within half its width of any piece (at least 4 px of grab), and a press
 * elsewhere in its box falls through to what is under. NULL for none.
 * dash cuts the stroke into marks and gaps: five floats - a mark, a gap, a
 * second mark, a second gap (repeat the pair for a plain dash) and the
 * offset into the pattern the stroke starts at - or NULL for a solid
 * stroke. The lengths are the ones SEEN, in logical px: every mark is
 * round-capped, so {6, 4, 6, 4, 0} is 6 px of ink and 4 of nothing at any
 * width up to 6 (SVG's stroke-dasharray measures the centre line: this is
 * its mark - width, gap + width), and a mark no longer than the stroke is
 * wide is a dot as wide as the stroke, its gap that much shorter. A gap
 * the dots overlap - a mark and its gap together no longer than the width
 * - closes, and the marks either side of it are one. The pattern runs
 * along the whole stroke, round corners and along a curve; growing the
 * offset moves the marks towards the first point. No gap left, a mark and
 * gap under a physical pixel together, or more than 16384 marks draws
 * solid. On the wire a dashed stroke is one
 * KUI_QUAD_SEGMENT per mark per piece the mark lies on, so a renderer
 * that draws a stroke draws a dashed one; it is hit along its whole
 * length, gaps included. */
void kui_polyline(KuiCtx *ctx, KuiStr label, const float *xy, size_t count,
                  float width, uint32_t color, bool curve, const float *dash,
                  const KuiSpec *spec, KuiValue *on_click, KuiValue *on_drag,
                  KuiValue *on_hover);
/* A filled polygon through `count` points at xy (x0, y0, x1, y1, ...): at
 * most eight - more are dropped with `polygon-points-truncated`, fewer than
 * three draw nothing - the fill in spec->bg (no bg, no fill). Placed like a
 * stroke: a float sized to its own bounding box, in the parent's box space.
 * The three payloads are taken as kui_open_with takes them: a fill with one
 * is hit by its OUTLINE - a press
 * inside it hits, a press in its box past the outline falls through - and
 * a clickable fill is a button to assistive technology, so name it. The
 * outline may be concave. On the wire it is one KUI_QUAD_FRAGMENT painted
 * by a WGSL function the core registers itself, reachable through
 * kui_fragment_source like any other. label keys the node (empty = a key
 * from the tree position); spec may be NULL; NULL for a payload is none. */
void kui_polygon(KuiCtx *ctx, KuiStr label, const float *xy, size_t count,
                 const KuiSpec *spec, KuiValue *on_click, KuiValue *on_drag,
                 KuiValue *on_hover);
/* The flat op form of a path (docs/adr/0040-a-path-is-a-mask-in-the-atlas.md):
 * a code, then its operands, every coordinate absolute in the parent's box
 * space. MOVE x y; LINE x y; QUAD cx cy x y; CUBIC c1x c1y c2x c2y x y; ARC
 * rx ry rotation_deg large sweep x y (the two flags 0 or 1); CLOSE. */
enum { KUI_PATH_MOVE = 0, KUI_PATH_LINE = 1, KUI_PATH_QUAD = 2, KUI_PATH_CUBIC = 3,
       KUI_PATH_ARC = 4, KUI_PATH_CLOSE = 5 };
/* How a path's inside is decided: SVG's default, or the polygon's rule. */
enum { KUI_FILL_NONZERO = 0, KUI_FILL_EVENODD = 1 };
/* OR'd into kui_path's and kui_path_d's fill_rule (ABI 34): the path turns,
 * so `rotate` is declared even when it is 0 and the path is boxed by the
 * square its turn sweeps on every frame. Without it a rotate of 0 with a
 * NULL pivot is no turn, the tight box - so a spinner passing through
 * exactly 0 changed box for that frame (backlog RG121). */
enum { KUI_TURNED = 0x100 };
/* Any outline - a pie wedge with a round arc, a map's region, an icon - as
 * `count` floats at `ops` in the flat op form (kui_path_parse makes it from
 * SVG path data): filled with spec->bg by fill_rule and, when width > 0,
 * stroked width wide in color (0xRRGGBBAA; 0 = the theme's foreground) over
 * the fill. Placed like a stroke: a float sized to its own bounding box, in
 * the parent's box space. The three payloads are taken as kui_open_with
 * takes them: a path with one is hit by its OUTLINE under the fill rule - a
 * press inside it hits, a press in its box past the outline falls through
 * (a stroke with no fill is hit by its stroke, as a line is; one over a
 * fill by both, out to the stroke's edge) - and a
 * clickable path is a button to assistive technology, so name it. On the
 * wire it is one KUI_QUAD_GLYPH_MASK per paint, fill and stroke, from the
 * glyph atlas - rasterized once per shape, scale and quarter-pixel
 * position, re-tinted for free - or a KUI_QUAD_TEXTURE when the mask is a
 * quarter of the biggest atlas page or more, or the path's ops change twice
 * within a few frames. rotate turns it, in turns clockwise, about pivot -
 * two floats in the path's own coordinates, NULL for the centre of its box -
 * and the turn is the quad's, not the mask's
 * (docs/adr/0041-a-mask-turns-about-its-centre.md): the path is boxed by the
 * square the turn sweeps, rasterized once upright, and its quads carry the
 * angle in KuiQuad.blur. 0 and NULL are no turn, the tight box; a path that
 * turns through 0 ORs KUI_TURNED into fill_rule (or names its pivot) so its
 * box does not change there. dash
 * cuts the stroke as kui_polyline's does - five floats, NULL for none -
 * restarting at every subpath; it is part of the stroke's mask, and one
 * whose offset changes every frame is a path that changes every frame. label
 * keys the node (empty = a key from the tree
 * position); spec may be NULL (no fill); NULL for a payload is none. Ops
 * that are not the flat form - a code that is not one, an op cut short -
 * raise path-malformed under the node's key and draw nothing. */
void kui_path(KuiCtx *ctx, KuiStr label, const float *ops, size_t count,
              uint32_t fill_rule, float width, uint32_t color, float rotate,
              const float *pivot, const float *dash, const KuiSpec *spec,
              KuiValue *on_click, KuiValue *on_drag, KuiValue *on_hover);
/* An SVG document in a box (ADR 0063): data is the markup, src a file read
 * once and again when it changes - one of the two, the other empty (data
 * wins). mode is a KUI_SVG_AUTO / PATHS / IMAGE, fit a KUI_SVG_CONTAIN /
 * COVER / FILL; color is what currentColor paints, 0 for the theme's
 * foreground. No width or height in spec is the document's own size, one
 * given keeps the aspect. label keys the node (empty = the tree position);
 * spec may be NULL; on_click is consumed. A document that does not parse
 * raises svg-malformed, a src that cannot be read svg-unreadable. */
void kui_svg(KuiCtx *ctx, KuiStr label, KuiStr data, KuiStr src, uint32_t mode,
             uint32_t fit, uint32_t color, const KuiSpec *spec,
             KuiValue *on_click);
/* SVG path data (M L H V C S Q T A Z, absolute or relative) to the flat op
 * form, through the one parser every binding uses. Returns how many floats
 * the form needs; they are written to out when cap holds them all, and not
 * at all otherwise - call once with cap 0 to size a buffer. 0 for data that
 * does not parse. */
size_t kui_path_parse(KuiStr d, float *out, size_t cap);
/* kui_path from SVG path data instead of the flat form: d goes through the
 * one parser every binding uses, and data that does not parse raises
 * `path-malformed` under the node's key and draws nothing. */
void kui_path_d(KuiCtx *ctx, KuiStr label, KuiStr d, uint32_t fill_rule,
                float width, uint32_t color, float rotate, const float *pivot,
                const float *dash, const KuiSpec *spec, KuiValue *on_click,
                KuiValue *on_drag, KuiValue *on_hover);
void kui_close(KuiCtx *ctx);

/* Scoped openers (backlog F261): a block that opens a frame or a node and
 * closes it at the block's end, as Odin's `if kui.box(...) {}` does, at no
 * run-time cost - each is a for loop that runs its body once:
 *
 *     KUI_FRAME(ctx, w, h, scale) {
 *         KUI_BOX(ctx, .width = {KUI_GROW, 1}, .bg = 0x202020ffu) {
 *             kui_text(ctx, KUI_STR("Hello from C"), &big);
 *         }
 *     }
 *
 * The spec is a KuiSpec's designated initializers; KUI_BOX(ctx, 0) is an
 * empty one. KUI_BOX_KEYED keys the node by a label, KUI_BOX_KEY also
 * writes the key kui_open_keyed returns into *key_out, and KUI_BOX_CLICK
 * gives it a click message - a fresh string value each frame, since
 * kui_open* keeps the one it is handed; it arrives as {tag: message}
 * (kui_event_message reads it). KUI_BOX_CLICK_MSG takes any message
 * instead, consumed the same way - kui_msg_int("row", "row", i) for a
 * click that says which row.
 *
 * Never break, return or goto out of one: that skips its close. Out of a
 * KUI_BOX it leaves the node open, which the unclosed-node warning names
 * when the frame finishes; out of a KUI_FRAME it leaves the frame
 * unfinished. `continue` is fine. C only: a compound literal from
 * designated initializers is not C++ (C++20's are order-bound); MSVC
 * needs /std:c11. */
#ifndef __cplusplus
#define KUI__CAT2(a, b) a##b
#define KUI__CAT(a, b) KUI__CAT2(a, b)
#define KUI__SCOPE_N(v, open, close) for (int v = ((open), 0); !v; v = 1, (close))
#define KUI__SCOPE(open, close) KUI__SCOPE_N(KUI__CAT(kui__once_, __COUNTER__), open, close)
#define KUI_FRAME(ctx, w, h, scale) \
    KUI__SCOPE(kui_frame_begin((ctx), (w), (h), (scale)), kui_frame_finish(ctx))
#define KUI_BOX(ctx, ...) \
    KUI__SCOPE(kui_open((ctx), &(KuiSpec){__VA_ARGS__}, NULL), kui_close(ctx))
#define KUI_BOX_KEYED(ctx, label, ...) \
    KUI__SCOPE(kui_open_keyed((ctx), KUI_STR(label), &(KuiSpec){__VA_ARGS__}, NULL), kui_close(ctx))
#define KUI_LIST(ctx, label, rows, row_h, first, last, ...) \
    KUI__SCOPE(kui_list_begin((ctx), KUI_STR(label), &(KuiSpec){__VA_ARGS__}, (rows), (row_h), (first), (last)), \
               kui_list_end(ctx))
#define KUI_LIST_ROW(ctx, index, message, ...) \
    KUI__SCOPE(kui_list_row((ctx), (index), &(KuiSpec){__VA_ARGS__}, (message)), kui_close(ctx))
#define KUI_BOX_KEY(ctx, key_out, label, ...) \
    KUI__SCOPE(*(key_out) = kui_open_keyed((ctx), KUI_STR(label), &(KuiSpec){__VA_ARGS__}, NULL), \
               kui_close(ctx))
#define KUI_BOX_CLICK(ctx, label, message, ...) \
    KUI__SCOPE(kui_open_keyed((ctx), KUI_STR(label), &(KuiSpec){__VA_ARGS__}, \
                              kui_value_str(KUI_STR(message))), \
               kui_close(ctx))
#define KUI_BOX_CLICK_MSG(ctx, label, message, ...) \
    KUI__SCOPE(kui_open_keyed((ctx), KUI_STR(label), &(KuiSpec){__VA_ARGS__}, (message)), \
               kui_close(ctx))
#endif

/* A lazy branch's builder (kui_lazy): your `user`, and the context to
 * build the branch's nodes through. */
typedef void (*KuiLazyFn)(void *user, KuiCtx *ctx);
/* A branch built only when it can be shown (docs/adr/
 * 0069-props-by-condition.md): `render` is called when the parent offers
 * need_w x need_h (0 for an axis it does not name) - the parent's content
 * box less its other in-flow children and gaps - and the branch is laid
 * out at exactly that size; with `query` (a KuiValue map of conditions:
 * width / height {below, above, band}, window, dark, ...) it is called
 * while they hold over the parent's size, the window's or the
 * environment's instead. `fallback` (NULL for none) is called otherwise.
 * Returns 1 for render, 0 for fallback, -1 for neither: on the first
 * frame, before any layout, the core lays out first and kui_rerun_owed
 * asks for the frame again. `on_query` (NULL for none) is the message the
 * decision's changes arrive as. Both builders run inside the branch's
 * node, which this opens and closes. */
int32_t kui_lazy(KuiCtx *ctx, float need_w, float need_h, const KuiValue *query,
                 const KuiValue *on_query, KuiLazyFn render, KuiLazyFn fallback,
                 void *user);
/* Whether a lazy branch's decision disagreed with the frame
 * kui_frame_finish just laid out: build the frame once more -
 * kui_frame_begin, the view, kui_frame_finish - before drawing it. kui_run
 * does this itself. */
bool kui_rerun_owed(KuiCtx *ctx);
void kui_text(KuiCtx *ctx, KuiStr text, const KuiTextStyle *style);
void kui_rich_text(KuiCtx *ctx, const KuiSpan *spans, size_t span_count,
                   const KuiTextStyle *base);
/* A terminal's screen as one node: rows x cols cells from `cells` (fewer draw
 * as blank), each shaped once per character and placed at col x cell_w ever
 * after, so a screen new every frame costs what a still one costs (~60 us
 * for 200 x 50). `style` sizes the cells (size, family/font, line_height as
 * the cell height); `spec` is the node's own - an on_key makes it the
 * terminal's sink, an on_click / on_drag carry cell: {row, col} on their
 * events - the payloads taken as kui_open_with takes them; label keys it
 * (empty = auto). cursor_shape is KUI_CELL_CURSOR_* or
 * 0 for none, at (cursor_row, cursor_col) in cursor_color. Its access role is
 * KUI_ROLE_TERMINAL, the rows joined as the value. */
void kui_cells(KuiCtx *ctx, KuiStr label, uint32_t rows, uint32_t cols,
               const KuiCell *cells, size_t count, const KuiTextStyle *style,
               const KuiSpec *spec, KuiValue *on_click, KuiValue *on_drag,
               KuiValue *on_key, uint32_t cursor_row, uint32_t cursor_col,
               uint32_t cursor_shape, uint32_t cursor_color,
               uint64_t origin_line);
uint64_t kui_child_key(KuiCtx *ctx, KuiStr label);
bool kui_is_hovered(KuiCtx *ctx, uint64_t key);
bool kui_is_pressed(KuiCtx *ctx, uint64_t key);
/* A hover group (KuiSpec.hover_group) by its name: whether any member is
 * hovered, or holds a press (backlog C92). */
bool kui_is_group_hovered(KuiCtx *ctx, KuiStr group);
bool kui_is_group_pressed(KuiCtx *ctx, KuiStr group);
/* Whether dragged files are over `key`, for drop-dependent
 * layout; the colour is KuiSpec.drop_bg. */
bool kui_is_drop_target(KuiCtx *ctx, uint64_t key);
/* The drop zone the dragged files are over, or 0 - what the host answers
 * the OS with after each kui_input_drag_files. */
uint64_t kui_drop_target(KuiCtx *ctx);
/* -- Measurement ---------------------------------------------------------- */
/* Measures text the way layout would, without adding a node: unwrapped with
 * max_w <= 0, else wrapped to max_w logical px; the style's wrap /
 * max_lines / ellipsis apply. Works before the first frame (at scale 1).
 * Size a column to its widest label, or pick the tier that fits, from these
 * numbers instead of constants. */
bool kui_measure_text(KuiCtx *ctx, KuiStr text, const KuiTextStyle *style,
                      float max_w, KuiTextMetrics *out);
bool kui_measure_rich_text(KuiCtx *ctx, const KuiSpan *spans, size_t span_count,
                           const KuiTextStyle *base, float max_w, KuiTextMetrics *out);
/* Where byte `byte` of that text lands once wrapped to max_w (unwrapped with
 * max_w <= 0), without a node: the rect kui_caret_rect gives once a text
 * node with the same text and style is laid out at that width, from the
 * text's own top-left rather than the viewport's. A byte past the text is
 * the end. Place a caret on the frame its text is new with it, before any
 * node drew that text - kui_caret_rect still answers for the old one. False
 * for a bad context, a NULL `out`, or no spans. */
bool kui_caret_in_text(KuiCtx *ctx, KuiStr text, const KuiTextStyle *style, float max_w,
                       size_t byte, KuiCaretRect *out);
bool kui_caret_in_rich_text(KuiCtx *ctx, const KuiSpan *spans, size_t span_count,
                            const KuiTextStyle *base, float max_w, size_t byte,
                            KuiCaretRect *out);
/* Where a point (logical viewport px, as a click or drag event carries it)
 * lands in the text the node `key` drew: a byte offset into that text and
 * the visual line, so a custom editor turns the event into a caret position
 * with one call instead of measuring prefixes or assuming a cell width. A
 * node holding several text runs (a `line` row of token runs) answers across
 * them in order. Answered from the frame that finished - the layout the
 * pointer was over. False for a key that drew no text. */
bool kui_text_hit(KuiCtx *ctx, uint64_t key, float x, float y, KuiTextHit *out);
/* Opens a context menu at (x, y) over `key`, with `count` items read from
 * `items`; the next frame draws it. Choosing a row posts a "menu" event on
 * `key` - its KuiSpec.on_menu message with menu:{role, item} in it, and
 * nothing to a node that declared no on_menu - and closes the menu, and a press outside it or
 * Escape closes it with nothing posted. False - and nothing opens - for a
 * key of 0, no items, or an item whose role this build does not know. */
bool kui_open_menu(KuiCtx *ctx, uint64_t key, float x, float y,
                   const KuiMenuItem *items, size_t count);
/* kui_open_menu held to max_w by max_h logical px, the menu and each of
 * its submenus: a row wider is ellipsized, a menu taller scrolls (backlog
 * F210). Zero or less on an axis leaves it to the room the menu is drawn
 * in - the window, or the display where the runner shows a menu that does
 * not fit in a window of its own. `flags`: KUI_MENU_IN_WINDOW keeps this
 * menu drawn in the window there, cut to it and scrolling; other bits are
 * ignored. A new function of ABI 39. */
#define KUI_MENU_IN_WINDOW 1u
bool kui_open_menu_with(KuiCtx *ctx, uint64_t key, float x, float y,
                        const KuiMenuItem *items, size_t count,
                        float max_w, float max_h, uint32_t flags);
/* Closes whatever menu is open; true when there was one. */
bool kui_close_menu(KuiCtx *ctx);

/* The application menu for this frame: `count` menus in bar order,
 * declared and - where the platform has no menu bar of its own - drawn
 * right here as a row of titles that drop their menus. One call and not
 * two,
 * because what the menu is and where its strip goes are one decision.
 * Where the platform owns the bar (kui_set_native_menu_bar) nothing is
 * drawn and the declaration still stands, so calling this unconditionally
 * is what a portable view does. Sticky and diffed, like kui_window_title:
 * a frame that does not call it leaves the last declaration in force, the
 * same one again changes nothing, and `count` of 0 takes the menu away.
 * False - declaring and drawing nothing - for a row whose role this build
 * does not know. Between kui_frame_begin and kui_frame_finish. It declares
 * no message, so a choice from it posts nothing: */
bool kui_menu_bar(KuiCtx *ctx, const KuiMenu *menus, size_t count);
/* kui_menu_bar whose choices arrive as `on_menu` (the menuBar element's
 * onMenu, ADR 0048) with menu:{role, item} in it, whether the row was
 * chosen in the frame's strip or from the platform's bar
 * (kui_activate_menu_bar_item). Part of the declaration, so sticky with
 * it. Consumes on_menu (NULL for a bar whose choices post nothing), also
 * when the call is refused, as kui_select_with does. A new function of
 * ABI 33. */
bool kui_menu_bar_with(KuiCtx *ctx, const KuiMenu *menus, size_t count, KuiValue *on_menu);
/* kui_menu_bar_with with the platform's standard menus kept around these
 * (the menuBar element's standardMenus,
 * docs/adr/0052-a-declared-bar-beside-the-standard-menus.md): on macOS the
 * process's application menu, the standard Edit menu, these menus in order
 * and the standard Window menu with its tiling and full-screen rows - so
 * adding one menu is declaring that one. None of these is then the
 * application menu, and a menu titled "Window" is only a menu. Where the
 * bar is drawn in the frame there are no standard menus and the bar is
 * these alone. Consumes on_menu as kui_menu_bar_with does. New in ABI 35. */
bool kui_menu_bar_standard_menus(KuiCtx *ctx, const KuiMenu *menus, size_t count,
                                 KuiValue *on_menu);
/* Whether the bar in force keeps the standard menus around its own: what a
 * host that hands the declaration to its own platform bar reads beside the
 * menus. False with no bar declared. New in ABI 35. */
bool kui_menu_bar_has_standard_menus(KuiCtx *ctx);
/* Tells the core the platform owns the menu bar, so kui_menu_bar draws
 * nothing and you are the one handing the declaration over (read it back
 * with the two calls below) and reporting what was chosen. Off by
 * default. */
void kui_set_native_menu_bar(KuiCtx *ctx, bool on);
/* How many menus the declaration in force has, writing its revision into
 * *revision when that is not NULL. The revision changes only when the
 * declaration does, so a host with a native bar rebuilds nothing until it
 * moves. */
size_t kui_menu_bar_menu_count(KuiCtx *ctx, uint64_t *revision);
/* Reads one menu back: its title into *label and its enabled state into
 * *enabled (either may be NULL), returning how many rows it has. Zero for
 * a menu past the end. *label is borrowed until the next call on this
 * context. */
size_t kui_menu_bar_menu(KuiCtx *ctx, size_t menu, KuiStr *label, bool *enabled);
/* Reads one row: its text into *label, its accelerator into *accel (empty
 * when it has none), its KUI_MENU_* role into *role and its
 * KUI_MENU_ITEM_* flags into *flags. Any out pointer may be NULL; both
 * strings are borrowed until the next call on this context. False for a
 * row that is not there. */
bool kui_menu_bar_item(KuiCtx *ctx, size_t menu, size_t item, KuiStr *label,
                       KuiStr *accel, uint32_t *role, uint32_t *flags);
/* Reports that the platform's menu bar chose row `item` of menu `menu`:
 * the same path a press on the drawn bar's row takes. Out of range does
 * nothing and returns false. */
bool kui_activate_menu_bar_item(KuiCtx *ctx, size_t menu, size_t item);
/* The same three for a row inside a submenu, by its path: `path` is
 * `depth` row indices, outermost first - {2} is the third row of the menu,
 * {2, 0} the first row of the submenu the third row opens. A depth of 1 is
 * the call above. kui_menu_bar_submenu_count is how many rows the row at
 * `path` opens: 0 for a row with no submenu, or one not there (a depth of
 * 0 is the menu's own rows). kui_activate_menu_bar_path refuses a row that
 * opens a submenu, as it refuses a dead one: the platform opens it. */
size_t kui_menu_bar_submenu_count(KuiCtx *ctx, size_t menu, const size_t *path, size_t depth);
bool kui_menu_bar_item_path(KuiCtx *ctx, size_t menu, const size_t *path, size_t depth,
                            KuiStr *label, KuiStr *accel, uint32_t *role, uint32_t *flags);
bool kui_activate_menu_bar_path(KuiCtx *ctx, size_t menu, const size_t *path, size_t depth);

/* The window's selected text - a `selectable` scope's, a `cells` grid's,
 * or the focused editor's, whichever it holds. False when nothing is
 * selected; *out is borrowed until the next selection call. */
bool kui_selection_text(KuiCtx *ctx, KuiStr *out);
/* The same selection with the formatting the text declared - bold, italic,
 * a span's own colour - for a host offering a second clipboard flavour.
 * Never a replacement for kui_selection_text. */
bool kui_selection_html(KuiCtx *ctx, KuiStr *out);
/* The text selection's two ends as the drag made them - the anchor where
 * the press landed, the focus where the pointer is - each as the data
 * index of the virtualised row it is in (-1 outside every virtualised
 * row) and the byte inside that row's own text. Directed, so a
 * Shift-press that kept the anchor reads as one.
 * False with no text selection; a grid's is kui_cell_selection. Any out
 * pointer may be NULL. */
bool kui_selection_ends(KuiCtx *ctx, int64_t *anchor_index, size_t *anchor_byte,
                        int64_t *focus_index, size_t *focus_byte);
/* A cells grid's selection, the window's when it lives in one: the grid's
 * key, the anchor and the focus as the drag made them - each an absolute
 * line (origin_line plus the row, so a scroll does not move it) and a
 * column - and whether it is a block rather than linewise. False when
 * the
 * window's selection is not a grid's; a text selection's ends are
 * kui_selection_ends. Any out pointer may be NULL. */
bool kui_cell_selection(KuiCtx *ctx, uint64_t *node, uint64_t *anchor_line,
                        size_t *anchor_col, uint64_t *focus_line, size_t *focus_col,
                        bool *block);
/* Selects everything in the scope `key` declared: every run of a
 * `selectable` container, or the whole screen of a `cells` grid. */
bool kui_select_all_in(KuiCtx *ctx, uint64_t key);
/* Drops the window's selection, whichever kind; true when there was one. */
bool kui_clear_selection(KuiCtx *ctx);

/* kui_request_copy's answer. */
enum { KUI_COPY_READY = 0, KUI_COPY_ASKED = 1, KUI_COPY_NOTHING = 2 };
/* Asks for the selection as text. KUI_COPY_READY writes it into
 * *out, borrowed until the next call on this context. KUI_COPY_ASKED means
 * the selection reaches rows a virtual list never built: a
 * "selectionrange" event, selectionrange:{from:{index, byte}, to:{index,
 * byte}} in the scope's on_selection_range message, is
 * in the queue, the rows behind that gap are yours, and answering with
 * kui_answer_selection_range hands the text back as a
 * KUI_MENU_ACTION_SET_CLIPBOARD. */
uint32_t kui_request_copy(KuiCtx *ctx, KuiStr *out);
/* Answers that ask with the text for the range it named, whole. False when
 * nothing asked - a late answer cannot overwrite what has been copied
 * since. */
bool kui_answer_selection_range(KuiCtx *ctx, KuiStr text);
/* The answer to a typeahead event (ADR 0070): `index` is the data row the
 * search names in the composite `key` that asked; the core goes there,
 * scrolling to a row the frame did not build and landing on it the frame
 * that builds it. False when that composite asked nothing, or focus has
 * left it. */
bool kui_answer_typeahead(KuiCtx *ctx, uint64_t key, uint64_t index);
/* The clipboard for an app that owns its text: an on_key sink
 * hears the raw Ctrl-c / Ctrl-v and binds them here. kui_set_clipboard
 * queues a KUI_MENU_ACTION_SET_CLIPBOARD with `text` (and `html` as a
 * second flavour beside it - empty for none, never instead of it);
 * kui_request_paste queues a KUI_MENU_ACTION_PASTE, which the host answers
 * with kui_input_commit so the text reaches the focused editor as typing
 * or the focused sink as a "text" event. Under kui_run the runner drains
 * both after every input and every frame; a host driving its own window
 * drains them with kui_take_menu_action as it does a menu's. */
void kui_set_clipboard(KuiCtx *ctx, KuiStr text, KuiStr html);
/* A secret for the clipboard, queued as a
 * KUI_MENU_ACTION_SET_CLIPBOARD_SECRET: the host writes it marked
 * concealed and transient, so no clipboard manager shows or keeps it.
 * Under kui_run the runner does. */
void kui_set_clipboard_secret(KuiCtx *ctx, KuiStr text);
/* A picture for the clipboard - `width` x `height` straight RGBA, what
 * kui_capture and kui_decode_image hand out, copied - queued as a
 * KUI_MENU_ACTION_SET_CLIPBOARD_IMAGE: "Copy image". Under kui_run the
 * runner writes it as the platform's image type. False, and nothing
 * queued, for NULL pixels or a size of zero. ABI 37. */
bool kui_set_clipboard_image(KuiCtx *ctx, const uint8_t *rgba, uint32_t width, uint32_t height);
/* Files for the clipboard, as a file manager's Copy puts them there -
 * "Copy file" on an attachment - count paths read from paths,
 * copied, queued as a KUI_MENU_ACTION_SET_CLIPBOARD_FILES with the paths
 * in its text a line each. Under kui_run the runner writes them as the
 * platform's file list. False, and nothing queued, for no paths; an empty
 * one is dropped. A new function of ABI 40 (backlog F247). */
bool kui_set_clipboard_files(KuiCtx *ctx, const KuiStr *paths, size_t count);
/* kui_request_paste's answer is kui_input_paste - the text and the
 * pasteboard's KUI_PASTE_* markers - or kui_input_commit, a paste nothing
 * marked. */
void kui_request_paste(KuiCtx *ctx);
/* One paste ask at a time: while one is unanswered a second
 * kui_request_paste is dropped, and the kui_input_commit that answers it -
 * send an empty one when the clipboard held nothing - lets the next
 * through. This reads whether one is out. */
bool kui_awaiting_paste(KuiCtx *ctx);
/* Tells the core this host shows menus itself, however the platform draws
 * them: the core then keeps the open menu as state and draws none of it.
 * Read what is open, show it, and report back with kui_activate_menu_item
 * or kui_close_menu. Off by default, which is the menu this library
 * draws. */
void kui_set_native_menus(KuiCtx *ctx, bool on);
/* What is open: how many rows the open menu has, writing the node it is
 * about into *target and where it opened (logical viewport px) into *x /
 * *y - any of the three may be NULL. 0 when no menu is open, which is
 * unambiguous because a menu never opens with no rows. */
size_t kui_menu_item_count(KuiCtx *ctx, uint64_t *target, float *x, float *y);
/* Reads one row of the open menu, spelled exactly as kui_menu_bar_item
 * spells a bar's: its text into *label, its accelerator into *accel (the
 * role's own where the row declared none, empty where there is neither),
 * its KUI_MENU_* role into *role and its KUI_MENU_ITEM_* flags into
 * *flags. Any out pointer may be NULL; both strings are borrowed until
 * the next call on this context. False for a row that is not there. */
bool kui_menu_item(KuiCtx *ctx, size_t item, KuiStr *label, KuiStr *accel,
                   uint32_t *role, uint32_t *flags);
/* Reports that the host's own menu chose row `index` - the same path a
 * press on the drawn menu's row takes; an index past the end closes the
 * menu and posts nothing. False when nothing was taken: no menu was
 * open, or the row cannot be chosen (disabled, a separator), in which
 * case the menu stays open and nothing is posted. */
bool kui_activate_menu_item(KuiCtx *ctx, size_t index);
/* The open menu's submenus, for a host that shows them itself: the same
 * three by path - `depth` row indices, outermost first, {1, 0} the first
 * row of the submenu the second row opens. kui_menu_submenu_count is how
 * many rows the row at `path` opens (0 for none; a depth of 0 is the
 * menu's own rows, as kui_menu_item_count counts them), kui_menu_item_path
 * reads one row as kui_menu_item does, and kui_activate_menu_path reports
 * one chosen - refusing a row that opens a submenu, a dead row and a
 * separator, with the menu left open and nothing posted. */
size_t kui_menu_submenu_count(KuiCtx *ctx, const size_t *path, size_t depth);
bool kui_menu_item_path(KuiCtx *ctx, const size_t *path, size_t depth, KuiStr *label,
                        KuiStr *accel, uint32_t *role, uint32_t *flags);
bool kui_activate_menu_path(KuiCtx *ctx, const size_t *path, size_t depth);
/* Tells the core this host can show the platform's definition panel
 * (macOS's Look Up). The standard Look Up row is then offered where it
 * means something and a force click over text asks for one; without it the
 * core neither offers nor asks. */
void kui_set_lookup_available(KuiCtx *ctx, bool on);
/* Drains one queued menu action (see KuiMenuAction); false when there are
 * none, and false with the action left queued when out is NULL or its size
 * is too small. Drain to empty after handling input, the way window
 * commands are. */
bool kui_take_menu_action(KuiCtx *ctx, KuiMenuAction *out);

/* File dialogs: ask for the platform's Open, Save or folder
 * dialog and hear the answer as a "files" event on the root, the message
 * kui_request_files was given with files:{paths} in it - the paths a drop
 * carries, none when the user cancelled - to whoever asked.
 * One dialog at a time. Under kui_run the runner shows it; a host driving
 * its own window drains it with kui_take_file_request and answers with
 * kui_input_files. */
enum { KUI_FILE_DIALOG_OPEN = 0, KUI_FILE_DIALOG_SAVE = 1, KUI_FILE_DIALOG_FOLDER = 2 };
/* [in] One entry of a dialog's file-type menu: extensions without the dot. */
typedef struct KuiFileFilter {
    KuiStr name;
    const KuiStr *extensions;
    size_t extension_count;
} KuiFileFilter;
/* [in] The dialog kui_request_files asks for. Zeroed, it is an Open dialog
 * for one file of any type. */
typedef struct KuiFileDialog {
    uint32_t mode;           /* KUI_FILE_DIALOG_* */
    uint32_t multiple;       /* nonzero: more than one file or folder */
    KuiStr title;            /* empty: the platform's own */
    const KuiFileFilter *filters; /* the first is chosen when it opens */
    size_t filter_count;
    KuiStr directory;        /* the folder it opens in; empty: the platform's */
    KuiStr file_name;        /* a save dialog's suggested name; empty: none */
} KuiFileDialog;
/* Asks for the dialog; `dialog` NULL is an Open dialog for one file, `tag`
 * may be NULL and is consumed. False when one is already out, or the mode
 * is not a KUI_FILE_DIALOG_*. */
bool kui_request_files(KuiCtx *ctx, const KuiFileDialog *dialog, KuiValue *tag);
/* Whether a file dialog asked for is still unanswered. */
bool kui_awaiting_files(KuiCtx *ctx);
/* Drains the dialog asked for, for a host that shows it itself: its mode,
 * whether it picks several, its title, folder and suggested name (empty
 * for none) and how many filters it offers. Any out pointer may be NULL;
 * the strings are borrowed until the next call on this context. False when
 * nothing is asked. */
bool kui_take_file_request(KuiCtx *ctx, uint32_t *mode, bool *multiple, KuiStr *title,
                           KuiStr *directory, KuiStr *file_name, size_t *filter_count);
/* Filter `i` of the dialog kui_take_file_request last handed out: its name
 * and its extensions joined with ';' ("png;jpg"). Borrowed until the next
 * call; false for a filter that is not there. */
bool kui_file_request_filter(KuiCtx *ctx, size_t i, KuiStr *name, KuiStr *extensions);
/* The dialog's answer: the `count` paths picked, none for a cancelled one.
 * With nothing asked it is dropped. */
void kui_input_files(KuiCtx *ctx, const KuiStr *paths, size_t count);
/* The caret rect for byte offset `byte` in that text: where a caret, a
 * selection edge or an IME candidate window goes. A byte past the text is
 * the end. False for a key that drew no text. */
bool kui_caret_rect(KuiCtx *ctx, uint64_t key, size_t byte, KuiCaretRect *out);
/* Where the OS candidate window goes while a composition is under way: the
 * focused editor's caret, or a custom editor's `line` carrying `caret`.
 * False when nothing with a caret is focused. A host driving its own window
 * reads it after each frame and hands it to the platform. */
bool kui_ime_rect(KuiCtx *ctx, KuiCaretRect *out);
/* -- Diagnostics ---------------------------------------------------------- */
/* Drains the warnings the core raised since the last call into out (up to
 * cap; the rest wait), returns the count. Each distinct (code, node) pair
 * is raised once. A host driving kui_frame_* drains them here, a test
 * asserts on them; kui_run prints them to stderr by itself in debug builds. */
size_t kui_take_warnings(KuiCtx *ctx, KuiWarning *out, size_t cap);
/* A standalone context starts with the checks OFF — a development build
 * turns them on; off costs nothing per frame. */
void kui_set_diagnostics(KuiCtx *ctx, bool on);
/* -- Input feel ------------------------------------------------------------ */
/* Whether a wheel's notch glides on a scroll container (ADR 0050): on by
 * default; off, a notch jumps on the next frame. The system's reduced
 * motion jumps either way. */
void kui_set_smooth_wheel(KuiCtx *ctx, bool on);
bool kui_smooth_wheel(KuiCtx *ctx);
/* Enables acceleration for rapid wheel notches on scroll containers.
 * Off by default. Pixel scrolling and scroll handlers are unaffected. */
void kui_set_wheel_acceleration(KuiCtx *ctx, bool on);
bool kui_wheel_acceleration(KuiCtx *ctx);
/* Maximum travel multiplier for rapid notches. Defaults to 2. */
void kui_set_max_wheel_acceleration(KuiCtx *ctx, float limit);
float kui_max_wheel_acceleration(KuiCtx *ctx);
/* How a wheel's notch scrolls: base travel per line (logical px, 48 by
 * default), the glide's response (seconds, 0.27) and its kick (0..1, 0.6).
 * Clamped into what the glide can use; a number that is not finite takes
 * the standard one. */
void kui_set_wheel_feel(KuiCtx *ctx, float line_px, float response, float kick);
/* Sets it to a preset by name, slow to fast: "gentle", "relaxed", "standard" (the
 * default), "brisk" (an alias of standard), "swift"; any case. False, and nothing
 * changed, for any other name. */
bool kui_set_wheel_preset(KuiCtx *ctx, KuiStr name);
/* The feel, read back as clamped; any out pointer may be NULL. */
void kui_wheel_feel(KuiCtx *ctx, float *line_px, float *response, float *kick);
/* How a held drag scrolls a container at its edge (ADR 0029): the edge
 * zone's depth (logical px, 60 by default), the speed at its edge (px/s,
 * 500) along a curve (its exponent, 2), a ramp while held (ramp_secs 1.5 to
 * ramp_max 6 times), a cap (px/s, 3000) and how far the pointer pulls back
 * before the ramp starts again (px, 8). Clamped into what the step can use;
 * a number that is not finite takes the standard one. kui's own caret drag
 * and drag-select go by it, and so does kui_edge_scroll. */
void kui_set_edge_scroll_feel(KuiCtx *ctx, float zone_px, float speed_px_s, float curve,
                              float ramp_secs, float ramp_max, float cap_px_s,
                              float pull_back_px);
/* Sets it to a preset by name, slow to fast: "gentle", "standard" (the
 * default), "brisk"; any case. False, and nothing changed, for any other
 * name. */
bool kui_set_edge_scroll_preset(KuiCtx *ctx, KuiStr name);
/* The feel, read back as clamped; any out pointer may be NULL. */
void kui_edge_scroll_feel(KuiCtx *ctx, float *zone_px, float *speed_px_s, float *curve,
                          float *ramp_secs, float *ramp_max, float *cap_px_s,
                          float *pull_back_px);
/* -- Devtools --------------- */
/* The core's devtools panel: the event stream, the runtime's facts and the
 * tree, drawn by the core beside the host's tree in the main window and
 * acted on inside kui_input, so nothing of it reaches the host's events.
 * KUI_DEVTOOLS=1 in the environment is the same call made by nobody, for a
 * window kui_run opens; a headless context never reads it. */
void kui_set_devtools(KuiCtx *ctx, bool on);
/* Where it sits: "left", "right", "bottom", "window" (one of its own, named
 * kui-devtools, opened through the ordinary KUI_CMD_OPEN — the host builds
 * nothing into it, and a KUI_CMD_REDRAW names it when it should be drawn
 * again) or "off" (hidden, the chords still live). False for any other
 * word. */
bool kui_set_devtools_dock(KuiCtx *ctx, KuiStr dock);
/* Whether the panel is on. */
bool kui_devtools(KuiCtx *ctx);
/* Where it sits, as the word kui_set_devtools_dock takes ("right" for the
 * side); the string is static. False on a bad context. */
bool kui_devtools_dock(KuiCtx *ctx, KuiStr *out);
/* Where the last frame laid the host out in its window, logical px: the
 * viewport with its origin - x is the pane's width under a left dock, the
 * rect is the whole window with the panel off, in its own window or in any
 * window but the main one, and zeros before the first frame. Scaled by the
 * frame's scale into physical px it is what separates the host's quads
 * from the dock's in kui_draw_data - all but the root's background, which
 * under a dock also fills the whole window beneath the pane. False on a
 * bad context, a NULL out or a short reservation. */
bool kui_host_rect(KuiCtx *ctx, KuiLayoutRect *out);
/* Seeds the panel's theme override, what its T and A chords cycle from:
 * base is "light", "dark" or empty for the app's own; accent a 0xRRGGBBAA
 * colour, or 0 for none. False for any other base word. */
bool kui_set_devtools_theme(KuiCtx *ctx, KuiStr base, uint32_t accent);
/* Respells the chord that moves the keyboard into the panel and back out
 * (and brings a hidden panel back) from its default "ctrl+shift+i":
 * "f12", "mod+shift+d" (mod is Command on macOS, Control elsewhere),
 * "⌥⌘I", any spelling a KuiMenuItem's accel takes. The panel's other
 * chords stay Ctrl+Shift+<letter>; with another chord set, Ctrl+Shift+I
 * reaches the host like any other press. False for a spelling kui cannot
 * name, which leaves the chord as it was. */
bool kui_set_devtools_key(KuiCtx *ctx, KuiStr key);
/* That chord, or the default, in its portable spelling ("ctrl+shift+i",
 * "f12", "super+alt+d"); borrowed until the next call. False on a bad
 * context. */
bool kui_devtools_key(KuiCtx *ctx, KuiStr *out);
/* A tab in the panel, in
 * one of two forms. kui_devtools_tab declares one an extension draws: name
 * is the tab's identity, label what the strip shows, component the full
 * namespace/name of what the extension provides - while the tab is on
 * show the panel places it in the tab's body with props (borrowed, NULL
 * for none; its on* entries are the messages its events reach you as) and
 * the panel's facts, and otherwise the extension is not asked. kui_devtools_tab_open declares one the host draws itself
 * and opens its content ONLY while the tab is on show: true means the
 * content node is open - build inside and kui_close - and false means the
 * tab was declared and nothing was opened, so skip the body and do not
 * close:
 *
 *     if (kui_devtools_tab_open(ctx, KUI_STR("syntax"), KUI_STR("Tree-sitter"))) {
 *         ...
 *         kui_close(ctx);
 *     }
 *
 * What the host builds is its own - its keys, its events - laid out and
 * painted as a layer over the panel's tab body, clipped to it, in the
 * dock's focus region. Both forms are made every frame, panel on or off;
 * a name declared twice in a frame warns duplicate-tab and keeps the
 * first, which is what a false from either says. */
bool kui_devtools_tab(KuiCtx *ctx, KuiStr name, KuiStr label, KuiStr component,
                      const KuiValue *props);
bool kui_devtools_tab_open(KuiCtx *ctx, KuiStr name, KuiStr label);
/* The panel's facts a tab reads: the node the tree
 * tab has selected, the tree row under the pointer, the node the picker is
 * over - each as a key, 0 for none. kui_set_devtools_selected selects (and
 * reveals) a node in the tree tab from outside it; 0 clears. */
uint64_t kui_devtools_selected(KuiCtx *ctx);
uint64_t kui_devtools_hovered(KuiCtx *ctx);
uint64_t kui_devtools_picked(KuiCtx *ctx);
void kui_set_devtools_selected(KuiCtx *ctx, uint64_t key);
/* Raises the panel's picker from outside it (an inspector in a declared tab
 * asking "which node?") or puts it away: the node under the pointer is
 * kui_devtools_picked while it is up, and the press lands it in
 * kui_devtools_selected. Raised while a declared tab is on show, the pick
 * leaves that tab up; raised otherwise - a tab named but not declared
 * yet included - it is the Ctrl+Shift+P pick and shows the tree tab.
 * kui_devtools_picking says whether it is up. */
void kui_set_devtools_pick(KuiCtx *ctx, bool on);
bool kui_devtools_picking(KuiCtx *ctx);
/* Shows the panel's tab named name from the host's side - what the strip's
 * click and Ctrl+Shift+N do, for a command that jumps to the host's own
 * tab: one of the panel's own ("facts", "events", "tree", "perf", in any case)
 * or a declared tab's, exactly as declared. A declared name the panel
 * does not list yet is kept and shows
 * once a frame declares it; the return says whether the panel lists it
 * now. A hidden panel comes back docked; kui_set_devtools is still the
 * host's to call. Once, not every frame: called each frame it would pin
 * the strip against the user's own clicks. kui_devtools_current_tab reads
 * the tab the panel is on, by the same names; borrowed until the next
 * call. */
bool kui_set_devtools_tab(KuiCtx *ctx, KuiStr name);
bool kui_devtools_current_tab(KuiCtx *ctx, KuiStr *out);
/* The key legend the panel's facts tab shows: count pairs, the keys in
 * keys and what each does in what, index for index. */
void kui_set_devtools_legend(KuiCtx *ctx, const KuiStr *keys, const KuiStr *what,
                             size_t count);
/* Turns the per-frame node snapshot behind kui_nodes on or off (off unless
 * a devtool asked: the copy is O(nodes) a frame). */
void kui_set_inspect(KuiCtx *ctx, bool on);
/* The last finished frame's nodes in tree order, as a list of maps - each
 * with key, parent, depth, kind, label, rect, role, text, flags, layer,
 * origin, children, the layout spec and events (the node's own payloads
 * by handler name) - what a tree view and a node inspector are built
 * from; read it with kui_value_at / kui_value_get. Rects are in your
 * viewport's logical px, like kui_layout_of's. Empty until
 * kui_set_inspect(ctx, true) and a frame after it. Borrowed until the
 * next call; NULL on a bad context. */
const KuiValue *kui_nodes(KuiCtx *ctx);
/* -- The recording --------------- */
/* What a window did, in frames and between them, on one clock
 * (docs/adr/0058-a-recording-is-a-timeline.md): what the devtools' Perf
 * tab shows and KUI_PERF_TRACE=path writes, under kui_run from the first
 * frame. Nothing is recorded unless something listens - the tab
 * recording or on show, the file, kui_set_perf_recording - and off,
 * every call here is a no-op on a flag; kui_perf_measuring says which,
 * so a host skips reading clocks of its own for them. Names are kept
 * for the session. */
bool kui_perf_measuring(KuiCtx *ctx);
/* A span named name, begun inside the one open now and recording the node
 * the builder has open (so one begun inside a pane lights that pane from
 * the panel). kui_span_begin returns its id, 0 while nothing is recorded;
 * kui_span_end ends it and any opened inside it and left open, and 0 or
 * an id with no begin is nothing. A span crosses a callback by its id; one
 * left open when its frame ends is closed there and marked cut. */
uint32_t kui_span_begin(KuiCtx *ctx, KuiStr name);
void kui_span_end(KuiCtx *ctx, uint32_t id);
/* A span timed elsewhere - a parse on another thread, a job - ms long,
 * ending now, on the track named for it. */
void kui_perf_measure(KuiCtx *ctx, KuiStr name, double ms);
/* Adds n to this frame's counter name. */
void kui_perf_count(KuiCtx *ctx, KuiStr name, int64_t n);
/* Sets the reading name - a footprint, a buffer's bytes - held until set
 * again. */
void kui_perf_gauge(KuiCtx *ctx, KuiStr name, double value);
/* Puts an instant on the timeline: a file opened, a command run. */
void kui_perf_mark(KuiCtx *ctx, KuiStr name);
/* Puts a line on the timeline - what the numbers beside it cannot say,
 * "editor moved, reads fs.stat" - shown in its frame's detail: at most 64
 * a frame and its gap, of 512 bytes each. A recording goes into bug
 * reports: the host's words, never what was typed. */
void kui_perf_note(KuiCtx *ctx, KuiStr text);
/* A span with no context at hand - inside a script runtime, a library deep
 * in a stack: on the recording of the context whose span is open on this
 * thread (its view's build, kui_run's callback, a span of the host's),
 * nested in the span open now, so it sits where it ran. 0 while no span
 * of a recording context is open on this thread. kui_thread_span_end ends
 * it and any opened inside it and left open; one still open when the
 * context's last span closes is closed there and marked cut. */
uint32_t kui_thread_span_begin(KuiStr name);
void kui_thread_span_end(uint32_t id);
/* Asks for a frame after this one, as `animate` does, and names why: the
 * frame's causes read "request: why". */
void kui_request_frame_for(KuiCtx *ctx, KuiStr why);
/* A wake named name reached this context: the next frame's causes read
 * "wake: name". For a host whose own thread or loop woke it; under
 * kui_run, kui_waker_wake_named notes it. */
void kui_note_wake(KuiCtx *ctx, KuiStr name);
/* Starts a recording, dropping what was kept, or stops one and keeps it -
 * the Perf tab's record button. kui_perf_recording says whether one runs. */
void kui_set_perf_recording(KuiCtx *ctx, bool on);
bool kui_perf_recording(KuiCtx *ctx);
/* What is kept - the last recording, or the frames the Perf tab shows - as
 * kui-trace bytes, *len of them: a .kuitrace file's. Borrowed until the
 * next call. NULL and 0 on a bad context. */
const uint8_t *kui_perf_trace(KuiCtx *ctx, size_t *len);
/* Writes out what the file KUI_PERF_TRACE names holds so far. False, with
 * the reason on stderr, when the write fails; true with no file. */
bool kui_perf_flush(KuiCtx *ctx);
/* The runner's waker (ADR 0058, decision 14): what a host's thread that
 * changed what the view shows (a PTY reader, a file watcher, a socket)
 * holds to get a frame drawn. kui_waker hands one out from a kui_run view
 * callback's context; NULL from any other - a standalone context's host
 * has its own way to wake its loop, and kui_note_wake to name it - and in
 * a build without the runner. Any thread may call the rest, at any rate:
 * wakes coalesce into the loop's next turn, and one after the run ended
 * is dropped. kui_waker_wake asks every window for a frame;
 * kui_waker_wake_at for one ms from now, the earliest asked for winning
 * (0 or less is now, INFINITY never); kui_waker_wake_named wakes under a
 * name, the next frame's causes reading "wake: name". kui_waker_clone is
 * another handle for another thread; free each with kui_waker_free. NULL
 * is nothing to all of them. */
typedef struct KuiWaker KuiWaker;
KuiWaker *kui_waker(KuiCtx *ctx);
void kui_waker_wake(const KuiWaker *w);
void kui_waker_wake_at(const KuiWaker *w, double ms);
void kui_waker_wake_named(const KuiWaker *w, KuiStr name);
KuiWaker *kui_waker_clone(const KuiWaker *w);
void kui_waker_free(KuiWaker *w);

/* File jobs. One owner thread per service. The service clones the runner
 * waker and wakes on an empty-to-ready transition. Pass NULL for polling
 * in your own loop. Drain until poll returns zero on every wake. */
typedef struct KuiFiles KuiFiles;
KuiFiles *kui_files_new(const KuiWaker *wake);
/* Request is a map with UTF-8 path and op (read, write, list, stat, remove,
 * rename, mkdir). Paths are relative to the working directory at submission.
 * Optional after (an earlier ID) orders execution and delivery even on
 * failure. read accepts max_bytes (default 256 MiB). write requires a byte
 * channel and accepts create_dirs (default false). rename requires to.
 * Inputs may be freed immediately. Returns a service-local ID or zero on
 * rejection with an owned error map if requested. No reply on rejection. */
uint64_t kui_files_start(KuiFiles *files, const KuiValue *request, const KuiChannel *data,
                         KuiValue **error);
/* Consume one ID. Both outputs are optional, owned by you, NULL if absent.
 * result has ok and on failure code and message. stat adds kind (file,
 * dir, other), size and modified (Unix ms, 0 if unavailable). data holds
 * read bytes or a list table (name, kind, size, modified). Free with
 * kui_value_free and kui_channel_free respectively. */
uint64_t kui_files_poll(KuiFiles *files, KuiValue **result, KuiChannel **data);
/* True prevents commitment. Expect one cancelled reply in that case. */
bool kui_files_cancel(const KuiFiles *files, uint64_t id);
/* Bytes or entries, total zero if unknown. False after poll or unknown ID. */
bool kui_files_progress(const KuiFiles *files, uint64_t id, uint64_t *done, uint64_t *total);
/* Stop accepting, wait up to ms, cancel on timeout (false). Poll or wait
 * again for final replies. Free discards outstanding replies and requests
 * cancellation without waiting. Committed work can finish after free.
 * Drain successfully before unloading the library. */
bool kui_files_shutdown(const KuiFiles *files, uint32_t ms);
void kui_files_free(KuiFiles *files);
/* -- Accessibility ---------------- */
/* The access tree of the last finished frame: fills out with up to cap
 * nodes in tree order (root first) and returns the total count, so a short
 * buffer can be resized and the call repeated. kui_access_attach (below)
 * hands it to the platform; a host wiring an accessibility layer of its
 * own reads it after each frame; a test asserts on it. Never asking costs
 * nothing. */
size_t kui_access_tree(KuiCtx *ctx, KuiAccessNode *out, size_t cap);
/* Says something once, with no node behind it: "Saved", "3 results".
 * `live` is KUI_LIVE_POLITE or KUI_LIVE_ASSERTIVE; KUI_LIVE_OFF and an
 * empty text are both no-ops, the first so a caller can gate politeness
 * without a branch. A region whose message is on screen is KuiSpec.live
 * instead. Call it where the event is handled: called from a frame builder
 * it fires every frame, which the core reports as "announcement-repeated". */
void kui_announce(KuiCtx *ctx, KuiStr text, uint32_t live);
/* Drains queued announcements into out (up to cap; the rest are dropped, so
 * size it generously) and returns the count. Drain every frame whether or
 * not assistive technology is attached and discard what you cannot deliver
 * — an announcement kept is an announcement said minutes late. kui_run
 * does this itself, and so does a context with kui_access_attach: there
 * this finds nothing. */
size_t kui_take_announcements(KuiCtx *ctx, KuiAnnouncement *out, size_t cap);
/* A request from assistive technology on a node: one KUI_ACCESS_* bit the
 * node advertises, with value the new text for KUI_ACCESS_SET_VALUE (empty
 * otherwise). Resolved like its pointer/keyboard equivalent: a click emits
 * the node's payload, focus lands on an editor, a slider's increment,
 * decrement or set value arrives on its on_change as change:{value,
 * phase} (a slider without on_change does not move), and a custom
 * editor's set value on its on_change as change:{text}. */
void kui_input_access(KuiCtx *ctx, uint64_t key, uint32_t action, KuiStr value);
/* The laid-out text of editor node key as runs (KuiAccessRun): fills out
 * with up to cap of them, returns the total. */
size_t kui_access_runs(KuiCtx *ctx, uint64_t key, KuiAccessRun *out, size_t cap);
/* A text request on an editor: KUI_ACCESS_SET_TEXT_SELECTION with the
 * selection as run positions (anchor the end that stays, focus the caret),
 * or KUI_ACCESS_REPLACE_SELECTED_TEXT / KUI_ACCESS_SET_VALUE with value. A
 * built-in editor applies it (its change event follows an edit); a custom
 * editor gets it as the event a user doing the same would cause, to apply
 * itself: a selection as select:{anchor:{line, offset}, focus:{line,
 * offset}} and a replacement as text:{text} in its on_key message, a set
 * value as change:{text} in its on_change (ADR 0047). */
void kui_input_access_text(KuiCtx *ctx, uint64_t key, uint32_t action,
                           uint64_t anchor_run, uint32_t anchor_char,
                           uint64_t focus_run, uint32_t focus_char, KuiStr value);
/* The platform's accessibility API on a window the host made (backlog
 * F269): VoiceOver, Narrator and Orca read this context's access tree, and
 * what they ask for - a press, a focus move, an edit - arrives as the input
 * it is. kui_run's windows have this already and need none of it. A host
 * with its own window attaches once, after making the window; from then on
 * the host loop's own calls carry it:
 *  - what a client asked is applied at the next kui_input_*, kui_poll_event
 *    or kui_frame_begin, its events polled like any input's;
 *  - kui_frame_finish takes the frame's announcements (so
 *    kui_take_announcements has nothing left to take) and, while a client
 *    listens, sends the tree when it changed. Until one asks, no tree is
 *    derived at all;
 *  - env.system.assistive reads KUI_ASSISTIVE_NONE, and LISTENING from a
 *    client's first ask.
 *
 * native_handle is the window's, per platform:
 *  - macOS: its NSView * (glfwGetCocoaView) or NSWindow *
 *    (glfwGetCocoaWindow; SDL3's SDL_PROP_WINDOW_COCOA_WINDOW_POINTER).
 *  - Windows: its HWND (glfwGetWin32Window;
 *    SDL_PROP_WINDOW_WIN32_HWND_POINTER), before the window is first
 *    shown: make it hidden (GLFW_VISIBLE false, SDL_WINDOW_HIDDEN), attach,
 *    then show it.
 *  - Linux: ignored, and NULL will do: AT-SPI is the application's, not a
 *    window's.
 * Call it on the thread that made the window (the main thread on macOS).
 * The platform asks during the host's event polling; a client's first ask
 * is answered by the next finished frame, and kui_owed has
 * KUI_OWED_REQUESTED set until it is. On macOS and Windows the ask also
 * posts the platform's empty event (what glfwPostEmptyEvent posts), so a
 * loop asleep in glfwWaitEvents or SDL_WaitEvent wakes for it. On Linux
 * use kui_access_set_waker below or wait with a timeout while attached.
 *
 * False for a NULL or borrowed context (a kui_run callback's), a handle the
 * platform does not take, a view that already has a bridge, and a library
 * built without the `access` feature (Cargo.toml). Attaching again
 * replaces the bridge. kui_access_detach takes it off, restoring the window
 * and env.system.assistive's "unknown"; do so before destroying the
 * window. kui_ctx_free detaches too.
 *
 * For an island (ADR 0076), attach only to the host window. Mirror each
 * action as a named control with a stable key in that context. Read the
 * island's track_layout rects with kui_layout_of, map them to the visible
 * bounds in window logical px, and position the HUD controls there with
 * KUI_FLOAT_VIEWPORT. Update on movement. Omit hidden controls and move
 * focus with kui_focus if its target disappears. */
bool kui_access_attach(KuiCtx *ctx, void *native_handle);
/* AT-SPI (Linux and BSD): supply the client area's origin and size in
 * physical screen pixels and the window's keyboard focus after attaching
 * and on move, resize, scale and focus changes. Where the compositor
 * withholds screen positions (Wayland), pass zero for x and y. */
void kui_access_window_state(KuiCtx *ctx, float x, float y, float w, float h, bool focused);
/* AT-SPI queues requests on a worker thread. wake(user) on that thread
 * must only post a nonblocking event (e.g. glfwPostEmptyEvent), never
 * call back into kui. Keep user alive until replacing or clearing wake
 * (NULL), detaching or freeing the context returns. Check kui_owed before
 * each wait, including just after registration. Both calls do nothing
 * without an attached bridge or on platforms other than AT-SPI. */
typedef void (*KuiAccessWakeFn)(void *user);
void kui_access_set_waker(KuiCtx *ctx, KuiAccessWakeFn wake, void *user);
void kui_access_detach(KuiCtx *ctx);
/* Styled button with hover/press states; payload consumed (may be NULL). */
void kui_button(KuiCtx *ctx, KuiStr label, KuiValue *payload);
/* kui_button with the rows the stock button admits read off spec - label
 * (the accessible name, when the text is not it), description, tooltip
 * (its description, and the hint floated while hovered) and disabled
 * (inert, and dimmed to half) - and every other field of spec ignored: the
 * button's look is its own (kui_core::widgets::button_spec), and a zeroed
 * KuiSpec is the schema default rather than "unset", so there is nothing
 * to merge; a button that needs another row is kui_open_keyed with a role.
 * Keyed by text. spec may be NULL (then this is kui_button); payload
 * consumed (may be NULL). */
void kui_button_with(KuiCtx *ctx, KuiStr text, const KuiSpec *spec, KuiValue *payload);
/* -- Widgets (the same kui_core::widgets every frontend uses) ------------ */
/* Body callbacks build content through the same ctx (see KuiViewFn). */
typedef void (*KuiViewFn)(void *user, KuiCtx *ctx);
/* Adaptive titlebar: drag strip, title, window buttons per the env facts. */
void kui_titlebar(KuiCtx *ctx, KuiStr title);
/* Titlebar hosting custom content built by body (tabs, search, ...). */
void kui_titlebar_with(KuiCtx *ctx, KuiViewFn body, void *user);
/* Min/max/close cluster; draws nothing when the OS provides controls. */
void kui_window_buttons(KuiCtx *ctx);
/* Hint floated below the enclosing node; gate on kui_is_hovered. */
void kui_tooltip(KuiCtx *ctx, KuiStr text);
void kui_tooltip_with(KuiCtx *ctx, KuiViewFn body, void *user);
/* Per-phase frame-latency bars (populated by kui_run; empty headless). */
void kui_latency_graph(KuiCtx *ctx);
/* The graph in a corner panel; x/y are KUI_START/CENTER/END. */
void kui_latency_hud(KuiCtx *ctx, uint32_t x, uint32_t y);
/* Single-line input with chrome, seeded with `initial`; returns the
 * editor key (kui_edit_text). It reports on that key in NULL messages: an
 * edit as {change:{text}}, Enter and Escape as an empty payload whose
 * KuiEvent.event is "submit" / "cancel". */
uint64_t kui_text_input(KuiCtx *ctx, KuiStr label, KuiStr initial);
/* kui_text_input with the messages it reports in (ADR 0047): an edit
 * arrives as {...on_change, change:{text}}, Enter as on_submit and Escape
 * as on_cancel, as declared; a NULL one is the field alone, as
 * kui_text_input sends it. With KUI_EDIT_VALUE in `flags`, `text` is the
 * field's value - brought back whenever the field's text differs - and
 * otherwise its seed; other flags are ignored. Consumes the three
 * messages. A new function of ABI 33. */
uint64_t kui_text_input_with(KuiCtx *ctx, KuiStr label, KuiStr text, uint32_t flags,
                             KuiValue *on_change, KuiValue *on_submit, KuiValue *on_cancel);
/* The stock select: a field showing the `current`th of `count` options
 * (-1 for none) that, clicked, opens the core's own menu of them under
 * it - the rows are the ones kui_open_menu takes, the current one drawn
 * checked. The host holds no open state; the choice arrives as a "menu"
 * event, {menu:{role, item}}, on the key this returns, and drawing the
 * field again with the new `current` is the whole loop. 0 for no label, no items, or a role this build does not
 * know; a `current` past the end or on a separator is none, with a
 * select-current-ignored warning on the field. */
uint64_t kui_select(KuiCtx *ctx, KuiStr label, const KuiMenuItem *items, size_t count,
                    int64_t current);
/* kui_select whose choice arrives as `on_menu` (consumed, also when the
 * call is refused), with {menu:{role, item}} in it, on the key this
 * returns - what tells one select's choice from another's without
 * matching keys (ADR 0047). NULL is a Null message: kui_select. */
uint64_t kui_select_with(KuiCtx *ctx, KuiStr label, const KuiMenuItem *items, size_t count,
                         int64_t current, KuiValue *on_menu);
/* The stock controls.
 * A toggle is drawn from the state `spec` declares - `checked`, and on a
 * checkbox `mixed` - labelled `text` and keyed by it; a press by the
 * pointer, Space, Enter or assistive technology posts `payload`
 * (consumed), and the host flips its model and draws it again. Of `spec`
 * (NULL = none of them) each reads checked, mixed, label, description,
 * tooltip and disabled, as kui_button_with reads its rows. Each returns
 * its key. */
uint64_t kui_checkbox(KuiCtx *ctx, KuiStr text, const KuiSpec *spec, KuiValue *payload);
uint64_t kui_radio(KuiCtx *ctx, KuiStr text, const KuiSpec *spec, KuiValue *payload);
uint64_t kui_switch(KuiCtx *ctx, KuiStr text, const KuiSpec *spec, KuiValue *payload);
/* The three with their label's line breaking: `label`'s wrap, max_lines
 * and ellipsis, and nothing else of it - the label's size, colour and face
 * stay the stock's (NULL: a label that wraps, as above). With ellipsis the
 * label is one line, cut with an ellipsis where the toggle is squeezed - a
 * list of long names in a narrow column - and still the toggle: a press on
 * it toggles, its name is the whole text, and while it is cut and hovered
 * the whole text floats as its hint, unless spec's tooltip says something
 * else. Backlog F184; new in ABI 35. */
uint64_t kui_checkbox_with(KuiCtx *ctx, KuiStr text, const KuiSpec *spec,
                           const KuiTextStyle *label, KuiValue *payload);
uint64_t kui_radio_with(KuiCtx *ctx, KuiStr text, const KuiSpec *spec,
                        const KuiTextStyle *label, KuiValue *payload);
uint64_t kui_switch_with(KuiCtx *ctx, KuiStr text, const KuiSpec *spec,
                         const KuiTextStyle *label, KuiValue *payload);
/* Opens a radio group named `label`: `spec`'s box rows (NULL = a column),
 * the group's role and name, the stock gap where spec has none. One Tab
 * stop whose arrows, Home and End move the choice and press the radio
 * they land on. Declare its kui_radio's, then kui_close. Its key. */
uint64_t kui_radio_group_open(KuiCtx *ctx, KuiStr label, const KuiSpec *spec);
/* The stock slider, named and keyed by `label`. Reads value_now /
 * value_min / value_max / value_step (by their KUI_VALUE_* bits),
 * value_text, on_change, width / min_w / max_w where set, label,
 * description, tooltip and disabled off `spec`. With on_change the core
 * proposes values from the pointer and the keys as the on_change message
 * with change:{value, phase} in it; declare the value back as value_now.
 * Its key. */
uint64_t kui_slider(KuiCtx *ctx, KuiStr label, const KuiSpec *spec);
/* The stock progress bar, named and keyed by `label` (backlog F267): the
 * slider's track and a fill, read-only. Reads value_now / value_min /
 * value_max (by their KUI_VALUE_* bits), value_text, width / min_w /
 * max_w where set, label, description and tooltip off `spec`, and role:
 * KUI_ROLE_METER makes it a meter (a level, not a task's progress), and
 * anything else is KUI_ROLE_PROGRESS. Without KUI_VALUE_NOW it is busy:
 * indeterminate to a reader, a third of the track filled in its middle.
 * It takes no focus; declare the new value each frame the task moves on,
 * and a reader hears it. Its key. */
uint64_t kui_progress(KuiCtx *ctx, KuiStr label, const KuiSpec *spec);
/* Editable text node (state retained by key), seeded with `initial` - or,
 * with KUI_EDIT_VALUE, held to it. Returns the node key. It reports in the
 * messages `spec` declares (ADR 0047): an edit as {...on_change,
 * change:{text}} with the whole text after it, Enter as on_submit and
 * Escape as on_cancel as declared, an edge as {...on_boundary,
 * boundary:{...}}. An editor that declares none sends nothing. */
uint64_t kui_text_edit(KuiCtx *ctx, KuiStr label, KuiStr initial,
                       const KuiTextStyle *style, uint32_t flags, const KuiSpec *spec);
/* kui_text_edit with a placeholder: what the editor shows, in the theme's
 * faint, while it is empty - never part of its text, and read as its
 * accessible description when spec gives none. An empty placeholder is
 * none. A new function, so no ABI bump. */
uint64_t kui_text_edit_placeholder(KuiCtx *ctx, KuiStr label, KuiStr initial,
                                   const KuiTextStyle *style, uint32_t flags,
                                   KuiStr placeholder, const KuiSpec *spec);
/* Borrowed view of an editor's text; valid until the next kui_edit_text call. */
bool kui_edit_text(KuiCtx *ctx, uint64_t key, KuiStr *out);
/* Replaces an editor's text, caret left at the end. Reaches an editor that
 * does not exist yet: the text is held for the frame that declares `key`
 * and seeds it there, over the `initial` that frame passes - held for that
 * one frame, so a key nothing declares on it drops its text with an
 * "edit-text-without-editor" warning. */
void kui_edit_set_text(KuiCtx *ctx, uint64_t key, KuiStr text);
/* The same by the label kui_text_edit / kui_text_input declares, for the
 * host that has no key: a key comes from an event the node fired, and an
 * editor opening for the first time has fired none. A declared label is
 * applied at once; one no frame has declared is held for the frame that
 * declares it, seeding a new editor over `initial` and replacing a
 * retained one's draft. A new function, so no ABI bump. */
void kui_edit_set_text_label(KuiCtx *ctx, KuiStr label, KuiStr text);
bool kui_is_focused(KuiCtx *ctx, uint64_t key);
void kui_frame_finish(KuiCtx *ctx);
/* Pointers valid until the next kui_frame_begin on this context. False -
 * writing nothing - for a NULL out or one whose `size` says it predates
 * this library; it returned void before that check existed, so a host that
 * ignores the result still compiles. */
bool kui_draw_data(KuiCtx *ctx, KuiDrawData *out);

/* -- Values -------------------------------------------------------------- */
/* A payload is one of seven shapes - null, bool, integer, float, string,
 * list, map - and an event carries every one of them: a key event's
 * `shift` is a bool, a drag's `dx` a float, a preedit's `cursor` a list
 * of two integers, the message around them whatever the view declared. Build one with
 * the constructors and read one with the `as_*` readers, each of which
 * answers false for a shape it is not, so a field's absence and a
 * field's shape are both something a host can branch on. */
KuiValue *kui_value_null(void);
KuiValue *kui_value_bool(bool v);
KuiValue *kui_value_int(int64_t v);
KuiValue *kui_value_float(double v);
KuiValue *kui_value_str(KuiStr s);
KuiValue *kui_value_map(void);
KuiValue *kui_value_list(void);
void kui_value_map_set(KuiValue *map, KuiStr key, KuiValue *val); /* consumes val */
void kui_value_list_push(KuiValue *list, KuiValue *val);          /* consumes val */
const KuiValue *kui_value_get(const KuiValue *v, KuiStr key);     /* borrowed */
/* Entry `i` of a list (borrowed; NULL past the end), and the `i`th (key,
 * value) of a map for walking one whose keys you do not know. */
const KuiValue *kui_value_at(const KuiValue *v, size_t i);
const KuiValue *kui_value_entry(const KuiValue *v, size_t i, KuiStr *key);
size_t kui_value_len(const KuiValue *v); /* a list's or map's entries; 0 otherwise */
/* True for the null value and for a NULL pointer alike, so a missing key
 * and an explicit null read the same. */
bool kui_value_is_null(const KuiValue *v);
bool kui_value_as_bool(const KuiValue *v, bool *out);
/* An integer as itself, a float truncated; the reader for a count, an
 * index, a byte offset. */
bool kui_value_as_int(const KuiValue *v, int64_t *out);
/* A float as itself, an integer widened; the reader for anything in
 * pixels - a drag's x/dx, a layout's rect, a resize's scale. */
bool kui_value_as_float(const KuiValue *v, double *out);
bool kui_value_as_str(const KuiValue *v, KuiStr *out);            /* borrowed */
void kui_value_free(KuiValue *v);

/* -- Messages -------------------------------------------------------------
 *
 * A handler's message comes back as the event's payload (ADR 0047), with
 * the event's data in one field named for the event, so its shape is the
 * shape the view gave it:
 *
 *   - a map arrives as itself plus that field: an on_drag of
 *     {kind:"pan"} as {kind:"pan", drag:{phase, x, y, dx, dy, ...}}, and a
 *     click's {kind:"row", row:3} as itself (a plain click carries no
 *     data);
 *   - a string or a number is not a map, so it arrives wrapped: a click's
 *     kui_value_str("harvest") as {tag:"harvest"}, never as the bare
 *     string;
 *   - a null message, kui_value_null(), arrives as the field alone.
 *
 * kui_event_message reads the name under all three - a map's `kind`, a
 * wrapped message's `tag` - and kui_event_data the event's field; neither
 * needs a host to know which shape a handler was given. kui_msg and
 * kui_msg_int build the map shape, the one every binding's messages take
 * (a Rust #[derive(Message)], an Odin struct, a Lua table with `kind`), so
 * a message with a field is one call:
 *
 *     kui_open_keyed(ctx, KUI_STR(key), &row_spec, kui_msg_int("row", "row", i));
 *     ...
 *     KuiStr name;
 *     int64_t row;
 *     if (kui_event_message(&ev, &name) && kui_str_eq(name, "row") &&
 *         kui_value_as_int(kui_value_get(ev.payload, KUI_STR("row")), &row))
 *         select(row);
 *
 * The constructors are library entry points (since alpha.73): each builds
 * its map directly, without temporary boxed values. The event readers
 * below are header-only. */

/* A NUL-terminated string as a KuiStr, for these helpers: KUI_STR is a
 * compound literal, which C++ (a host including this header) has not. */
static inline KuiStr kui__cstr(const char *s) {
    KuiStr out;
    out.ptr = (const uint8_t *)s;
    out.len = strlen(s);
    return out;
}

/* The message's name: `kind` of a map, `tag` of a string or number the
 * core wrapped, the string itself for a payload that is one. False, *name
 * untouched, for a NULL payload or a message that names nothing (a null
 * message, a map without `kind`). Borrowed from the payload. */
static inline bool kui_event_message(const KuiEvent *ev, KuiStr *name) {
    if (!ev || !ev->payload) return false;
    return kui_value_as_str(ev->payload, name) ||
           kui_value_as_str(kui_value_get(ev->payload, kui__cstr("kind")), name) ||
           kui_value_as_str(kui_value_get(ev->payload, kui__cstr("tag")), name);
}

/* The event's data: the payload's field named for KuiEvent.event -
 * {x, y, dx, dy, phase, ...} on a drag, {text} on a change. NULL for an
 * event that carries none. Borrowed from the payload. */
static inline const KuiValue *kui_event_data(const KuiEvent *ev) {
    return ev && ev->payload ? kui_value_get(ev->payload, ev->event) : NULL;
}

/* {kind}: the message a click, a toggle or a menu choice is declared
 * with when it needs no field. Owned by you until a handler consumes it.
 * Copies the NUL-terminated name; NULL answers NULL. */
KuiValue *kui_msg(const char *kind);

/* {kind, field: n}: a message that says which - a row's index, an item's
 * id. Add more fields with kui_value_map_set on what it returns. Copies
 * both NUL-terminated strings; either NULL answers NULL. A field named
 * "kind" replaces the name, as kui_value_map_set does. */
KuiValue *kui_msg_int(const char *kind, const char *field, int64_t n);

/* -- Windowed runner (winit + wgpu), blocks until the window closes ------ */
/* These two are the library's `runner` feature, on by default and the only
 * thing in it. They are also the only two entry points that need
 * the GUI runtime - winit, wgpu, kira, accesskit - and it is most of the
 * library's size: the release cdylib is 12.3 MB with them and 5.1 MB
 * without (x86_64-pc-windows-msvc). A host that already has a window and
 * draws the display list itself builds
 *
 *     cargo build -p kui-ffi --no-default-features --features access --release
 *
 * (`access` keeps kui_access_attach's bridge; leave it out and that call
 * answers false) and these two are simply absent - a link error naming them, not a stub
 * that fails at run time. Everything else in this header is always there. */
typedef void (*KuiEventFn)(void *user, const KuiEvent *ev);
bool kui_run(KuiStr title, KuiViewFn view, KuiEventFn on_event, void *user);

/* What the next kui_run / kui_run_with calls as its window goes for good -
 * the close button, Quit from the menu or the dock, a KUI_WINDOW_CLOSE on
 * it - once, with the `user` the run's view and on_event get, before
 * kui_run returns or the process exits. On macOS a Quit ends the process
 * from inside the run: kui_run never returns and nothing after it runs,
 * so this is the only thing a host runs on Cmd-Q - save here what you
 * would lose with the window (a session, a draft, a position). Nothing
 * draws by then. The last call before the run wins, and the run takes it,
 * so the next run starts with none. A free function: kui_run's app is
 * three arguments and not a struct, and KuiRunConfig is the window. */
typedef void (*KuiTeardownFn)(void *user);
void kui_on_teardown(KuiTeardownFn teardown);

/* The icon every window of the next kui_run / kui_run_with is created
 * with: `rgba` is width x height pixels, four bytes each,
 * row by row from the top left, alpha not premultiplied - copied, so the
 * buffer is yours again on return. `resource`, on Windows, is an icon
 * resource in your executable - the `1 ICON "app.ico"` line of its .rc,
 * the icon Explorer already draws for the file - and wins there, each of
 * the title bar and the taskbar loading the frame drawn for its size; a
 * resource the executable lacks is said on stderr and the pixels are used.
 * NULL, 0, 0 is no pixels and 0 no resource; all four zero clears it.
 * Windows shows the icon in the title bar, Alt-Tab and the taskbar, X11 in
 * the window manager's. A macOS window has no icon, so there the pixels
 * are the app's, in the Dock and Cmd-Tab while it runs, unless the app is
 * a bundle whose Info.plist names an icon, which wins (backlog F181);
 * Wayland draws the .desktop file's. Returns false with the
 * reason on stderr - a zero side with pixels, a side with none, a resource
 * past 65535 - keeping what was set before. The last call before the run
 * wins, and the run takes it. A free function for kui_on_teardown's
 * reason: kui_run takes no config (ABI still 18). */
bool kui_set_icon(const uint8_t *rgba, uint32_t width, uint32_t height, uint32_t resource);

/* The name the Linux desktop knows every window of the next kui_run /
 * kui_run_with by (backlog F172): the Wayland app_id and both halves of
 * the X11 WM_CLASS. A compositor matches it to `<id>.desktop` and shows
 * the window with that file's Icon=, which is the only icon a Wayland
 * window has; an X11 window manager matches the file whose StartupWMClass
 * it is. Without it a Wayland window has no app_id and the generic icon.
 * The string is copied; an empty one clears it. Nothing on Windows or
 * macOS. The last call before the run wins, and the run takes it. A free
 * function for kui_set_icon's reason (a new symbol, ABI unchanged). */
void kui_set_app_id(KuiStr id);

/* The runner's image decoder (backlog F138), the one its wallpaper uses:
 * PNG, JPEG, WebP or GIF bytes (an animated file's first frame) to
 * straight RGBA, *width x *height pixels, four bytes each, row by row from
 * the top left, alpha not premultiplied - what kui_add_image,
 * kui_update_image and kui_set_icon take. Free the pixels with
 * kui_pixels_free. NULL, with the reason on stderr and both sides 0, for
 * bytes that are not an image or do not decode. */
uint8_t *kui_decode_image(const uint8_t *bytes, size_t len, uint32_t *width, uint32_t *height);
/* Every frame of an animated GIF, PNG (APNG) or WebP, each the whole
 * canvas (the file's partial frames composited): *count frames back to
 * back, width * height * 4 bytes each, and *delays - inside the same
 * allocation - the seconds each shows; a GIF frame asking for 10 ms or
 * less shows for 100, as browsers show it. *loops is how many times the
 * sequence plays, 0 for ever. A still image is one frame with an infinite
 * delay. One kui_pixels_free frees pixels and delays. NULL, with the
 * reason on stderr and every out 0, for bytes that do not decode. */
uint8_t *kui_decode_animation(const uint8_t *bytes, size_t len, uint32_t *width,
                              uint32_t *height, uint32_t *count, uint32_t *loops,
                              const double **delays);
/* Which of count frames shows `elapsed` seconds after the animation
 * started, playing loops times (0 for ever); *next, when not NULL, is the
 * seconds after the start the next frame is due - the start plus it is
 * what kui_request_frame_at takes - and INFINITY once a finite animation
 * has played out. A view keeps the start on the frame clock (kui_now), calls
 * this, kui_update_image when the index moved, and asks for the next. */
uint32_t kui_animation_at(const double *delays, uint32_t count, uint32_t loops, double elapsed,
                          double *next);
/* The context's last finished frame as pixels (backlog C55): drawn again
 * from its draw list on a GPU device of the process's own, with no window,
 * and read back - *width x *height physical pixels, four bytes each (RGBA),
 * row by row from the top left, alpha not premultiplied, over the theme's
 * bg; what a window shows, less what the OS draws behind a translucent one.
 * Between frames: a standalone context after kui_frame_finish. The first
 * call opens the device (tens of ms). Free with kui_pixels_free. NULL, with
 * the reason on stderr and both sides 0, for a context with no finished
 * frame, a frame past the device's largest texture, or no GPU adapter. */
uint8_t *kui_capture(KuiCtx *ctx, uint32_t *width, uint32_t *height);
/* Asks for the next frame the context's window draws, written to path as a
 * picture (ADR 0055); the extension is the format: .png, .jpg / .jpeg
 * (quality 90, alpha dropped), .webp (lossless) or .gif. A non-NULL
 * message (consumed) is what the "capture" event arrives as, with
 * capture:{phase="saved"|"failed", path, width, height, frames, seconds,
 * error} in it; NULL writes the file and says nothing. Called from a view,
 * the frame is the one that view builds; between frames it asks for one.
 * Under kui_run the runner serves it after the frame is drawn; a host
 * driving a standalone context calls kui_serve_captures after each frame.
 * False for an empty path. */
bool kui_capture_to(KuiCtx *ctx, KuiStr path, KuiValue *message);
/* Asks for the next frame drawn, put on the clipboard as a picture - "Copy
 * screenshot" (ADR 0055): served as kui_capture_to is, queued as a
 * KUI_MENU_ACTION_SET_CLIPBOARD_IMAGE, and answered in `message` with
 * capture:{phase, path:"", width, height, frames:1}. ABI 37. */
bool kui_capture_to_clipboard(KuiCtx *ctx, KuiValue *message);
/* Asks for every frame the window draws from the next one on, written to
 * path as an animation when kui_stop_recording ends it: .png / .apng (an
 * animated PNG) or .gif, playing for ever, each frame shown from when it
 * was drawn until the next on the frame clock. message as
 * kui_capture_to's, heard once the file is written, with the frames drawn
 * and its seconds. One asked for while one runs fails, naming that one. */
bool kui_record_to(KuiCtx *ctx, KuiStr path, KuiValue *message);
/* Ends the recording with the next frame drawn, which it leaves out, and
 * has the file written. Nothing, with none running. */
void kui_stop_recording(KuiCtx *ctx);
/* A standalone context's driver serves what kui_capture_to, kui_record_to
 * and kui_stop_recording asked, against the frame kui_frame_finish ended:
 * files written, and a capture event for kui_poll_event for each that
 * named a message (phase "failed", error "no GPU ...", on a machine with
 * none). Does nothing for the context kui_run's view is handed: the
 * runner serves its window's. */
void kui_serve_captures(KuiCtx *ctx);
/* What kui_encode_image writes, and of them PNG (an animated PNG) and GIF
 * what kui_animation_encoder_new writes. */
enum { KUI_ENCODE_PNG = 0, KUI_ENCODE_JPEG = 1, KUI_ENCODE_WEBP = 2, KUI_ENCODE_GIF = 3 };
/* Straight RGBA - width x height pixels, four bytes each, what
 * kui_capture and kui_decode_image hand out - as a file's bytes, *len of
 * them, with the runner's encoder: a capture kept as a file. PNG lossless
 * at the fast setting; JPEG at quality 1-100 (0 is 90), alpha dropped;
 * WebP lossless; GIF in 256 colours, a pixel opaque or transparent. Free
 * with kui_pixels_free. NULL, with the reason on stderr and *len 0, for a
 * format not listed, a size of zero, NULL pixels, or a GIF past 65535
 * pixels a side. */
uint8_t *kui_encode_image(uint32_t format, const uint8_t *rgba, uint32_t width, uint32_t height,
                          uint32_t quality, size_t *len);
/* Shows the file or folder at `path` in the system's file manager:
 * selected in Finder or Explorer, its folder opened elsewhere. Returns
 * once the file manager has started; false, with the reason on stderr,
 * for a path that does not exist or a tool that would not start. What a
 * host applies a KUI_MENU_ACTION_SHOW_IN_FOLDER with. */
bool kui_show_in_folder(KuiStr path);
/* Opens the recording at path in kui-perf, the trace inspector: `kui perf
 * path` with the runner's kui, else the kui on PATH (backlog F253). False,
 * with the reason on stderr, for a file that does not exist or no kui that
 * would start. */
bool kui_open_recording(KuiStr path);
/* Opens `target` with what the system opens it with: a file in its app,
 * a folder in the file manager, a URL (https:, mailto:, ...) in the
 * browser or mail client. Returns once that has started; false, with the
 * reason on stderr, for a path that does not exist or a tool that would
 * not start. */
bool kui_open_external(KuiStr target);
/* An animated PNG or GIF written a frame at a time (ADR 0054): each frame
 * the whole width x height canvas as straight RGBA, of which the encoder
 * keeps the rectangle that changed; a frame that changed nothing adds its
 * time to the one before, and one shorter than the format shows (1 ms for
 * PNG, 20 ms for GIF) gives its time to the next. loops is how many times
 * it plays, 0 for ever. NULL, with the reason on stderr, for a format
 * other than KUI_ENCODE_PNG or KUI_ENCODE_GIF or a size it cannot hold. */
typedef struct KuiAnimationEncoder KuiAnimationEncoder;
KuiAnimationEncoder *kui_animation_encoder_new(uint32_t format, uint32_t width, uint32_t height,
                                               uint32_t loops);
/* Adds a frame that shows for `seconds`. False, with the reason on stderr,
 * for NULL pixels or a time that is negative or not finite. */
bool kui_animation_encoder_add(KuiAnimationEncoder *enc, const uint8_t *rgba, double seconds);
/* The file's bytes, *len of them, freed with kui_pixels_free; the encoder
 * is gone either way. NULL, with the reason on stderr and *len 0, when no
 * frame was added. */
uint8_t *kui_animation_encoder_finish(KuiAnimationEncoder *enc, size_t *len);
/* Drops an encoder without writing it; NULL is nothing. */
void kui_animation_encoder_free(KuiAnimationEncoder *enc);
/* Frees what kui_decode_image, kui_decode_animation, kui_capture,
 * kui_encode_image or kui_animation_encoder_finish returned; NULL is
 * nothing. Only those pointers. */
void kui_pixels_free(uint8_t *pixels);

/* What kui_run's window opens as: the chrome, the antialiasing and the
 * diagnostics words KuiRunConfig takes. Zero is the default of each. */
enum { KUI_CHROME_NATIVE = 0, KUI_CHROME_CUSTOM = 1, KUI_CHROME_BORDERLESS = 2 };
enum { KUI_TEXT_AA_AUTO = 0, KUI_TEXT_AA_GRAYSCALE = 1, KUI_TEXT_AA_SUBPIXEL = 2 };
enum { KUI_DIAG_DEFAULT = 0, KUI_DIAG_ON = 1, KUI_DIAG_OFF = 2 };
/* How tall the titlebar strip is under KUI_CHROME_CUSTOM. On macOS it is
 * AppKit's titlebar, made with an empty toolbar, and so where the traffic
 * lights sit: the standard one (32 pt with them at 9,9 on macOS 27), a
 * compact toolbar's (40, at 12,13), a full toolbar's (52 about them, at
 * 19,19); the runner measures what the window got into the env's controls
 * rect and the window's titlebar_h metric. On Windows and Linux MEDIUM and
 * TALL make the window's titlebar_h metric 40 and 52 in place of the
 * caption's 32 or 34. Either is kept through a kui_metrics_set whose
 * titlebar_h is the stock number, and kui_titlebar lays out against it. */
enum { KUI_TITLEBAR_STANDARD = 0, KUI_TITLEBAR_MEDIUM = 1, KUI_TITLEBAR_TALL = 2 };

/* [in] How kui_run_with opens its window: the options a Rust host's
 * Launcher has and Node's WindowOptions carry, as one struct. Read
 * literally, so start from KUI_RUN_CONFIG_INIT (every zero) or pass NULL
 * for exactly that: a 960x640 native window, unbounded, antialiasing
 * chosen by the GPU, diagnostics as the build has them. A word this
 * build does not have - a chrome past KUI_CHROME_BORDERLESS, a size that
 * is not a size - makes kui_run_with return false before any window
 * opens, with the reason on stderr, rather than open something else. */
typedef struct KuiRunConfig {
    float width, height;   /* initial inner size, logical px; 0,0 = 960x640;
                            * both or neither. Clamped into the bounds
                            * below; KUI_WINDOW=WxH still overrides. */
    float min_w, min_h;    /* smallest inner size the user may resize to;
                            * a 0 side is unbounded, so one side may stand */
    float max_w, max_h;    /* largest; a max below its min loses to it */
    uint32_t chrome;       /* KUI_CHROME_*: with KUI_CHROME_CUSTOM the view
                            * draws kui_titlebar and the runner synthesizes
                            * edge resizing and double-click maximize */
    uint32_t text_aa;      /* KUI_TEXT_AA_*; KUI_TEXT_AA=gray|subpixel in
                            * the environment still overrides */
    uint32_t diagnostics;  /* KUI_DIAG_*: the window's, over what
                            * kui_set_diagnostics set on the context; the
                            * default is the build's (debug on, release off) */
    uint32_t frame_latency; /* frames queued ahead of the one on screen;
                            * 0 = the default, 2 (every vsync gets a frame
                            * at light load; on macOS 14+ back-to-back
                            * frames start at the vsync, so it costs no
                            * latency), and 1 on Windows, where one already
                            * gets every vsync. KUI_FRAME_LATENCY in the
                            * environment still overrides. ABI 19. */
    uint32_t backdrop;     /* KUI_BACKDROP_*: what shows through the
                            * window's transparent pixels - the desktop, a
                            * live blur of it, or a steady tint of it - where
                            * the platform can; 0 is opaque. What the window
                            * got is kui_ctx_backdrop, in the view. ABI 26. */
    uint32_t titlebar;     /* KUI_TITLEBAR_*: the titlebar strip's height
                            * under KUI_CHROME_CUSTOM - on macOS AppKit's,
                            * and so where the traffic lights sit, elsewhere
                            * the titlebar_h metric; 0 is the standard one.
                            * ABI 28. */
} KuiRunConfig;
#define KUI_RUN_CONFIG_INIT ((KuiRunConfig){0})

/* kui_run with a window of your choosing and the context's registrations
 * (ABI 16). `config` is the window, NULL for every default.
 * `ctx`'s core becomes the window's: the fonts, images, sounds, tokens,
 * theme, devtools doors, kui_set_native_menus and text-cache budget you
 * registered on it before the call reach the window, and the handles you
 * minted keep drawing there - register, then run, in the order a Node
 * host does. The context is left with a fresh core and no extensions,
 * still yours to free. NULL for both is kui_run.
 *
 * The extensions come along the same way: make a context,
 * kui_ctx_add_extension each plugin into it - kui_ctx_extension_error says
 * why one was refused, before any window opens - and hand it here. Your
 * view places their components with kui_component exactly as it would
 * headless, and what an instance emits reaches your on_event as the
 * message you passed for it.
 *
 * The context's env.system comes along too, as the window's pin: whatever
 * you pushed with kui_env_set_system before handing the context here is
 * laid over the OS's reading before every frame, for the life of the
 * window. kui_env_set_system(ctx, 0, 0, KUI_MOTION_REDUCED, empty) and then
 * kui_run_with(ctx, ...) opens the window as a user who asked for less
 * motion sees it, on a machine whose owner did not; the zero (unknown)
 * fields are not pinned and keep following the OS, whose changes to them
 * still arrive as the `system` event, carrying the pin. A context never
 * told anything pins nothing, so this changes nothing for a host that only
 * loads plugins into it. It is the launcher's option and not an
 * environment variable on purpose: a shipped app's motion is its own code's
 * decision. */
bool kui_run_with(KuiCtx *ctx, KuiStr title, const KuiRunConfig *config,
                  KuiViewFn view, KuiEventFn on_event, void *user);

/* -- Extension ABI: C as the guest rather than the host ------------------
 *
 * The other direction from everything above. A host that already owns the
 * window - a Rust app, or anything else driving a Core - loads a shared
 * library and gives it a share of each frame: it draws into the host's tree,
 * keeps its own state, and gets back the events its own nodes emitted and
 * no others. Same deal a Lua extension gets
 * (examples/lua/features/slots/panel.lua), and the loader on the host's side is
 * kui_ffi::CExtension.
 *
 * YOU define these eight; the library only calls them. Two are required -
 * kui_ext_abi and kui_ext_view - and the host refuses to load a plugin
 * without either. The other six are optional, and a missing one is not an
 * error:
 *
 *   kui_ext_abi      REQUIRED. Your KUI_ABI_VERSION. The host refuses a
 *                    mismatch, which is the check a C host makes for itself
 *                    against kui_abi_version(), and it refuses absence the
 *                    same way: a plugin built against a header from before
 *                    this symbol existed is exactly the mismatched plugin
 *                    the check is for, so "absent" cannot mean "unchecked".
 *   kui_ext_name     A name for logs; a NUL-terminated static string. Absent
 *                    = the library's file stem.
 *   kui_ext_init     Your state, handed back to every call below. Absent =
 *                    NULL, which is fine for a stateless panel.
 *   kui_ext_view     REQUIRED. Called once per frame per instance of yours
 *                    the host placed, with a context borrowing the host's
 *                    frame. Call the kui_open / kui_text / kui_close
 *                    builders on it; the nodes are tagged with the origin
 *                    the host assigned you and keyed under the instance.
 *                    It is alive for that one call only - store nothing -
 *                    and the input, frame and draw entry points do not
 *                    apply to it, since the host drives those.
 *                    kui_instance_name says which component this is
 *                    ("root" for your view) and kui_instance_params what
 *                    the host passed with it.
 *   kui_ext_components The components you provide (ADR 0060): a pointer to
 *                    an array of KuiStr you keep alive for as long as you
 *                    are loaded, and its count through the out-pointer.
 *                    Read once, at load. Placed by a host with
 *                    kui_component as often as it likes; call kui_children
 *                    where the host's children go, and answer an event with
 *                    kui_emit to raise one of its events. Absent, or an
 *                    empty array = you provide only "root", drawn once
 *                    after the host's view unless the host places it.
 *   kui_ext_contributions What you add to other people's slots (ADR 0067):
 *                    a pointer to an array of KuiContribution you keep
 *                    alive for as long as you are loaded, and its count
 *                    through the out-pointer. Read once, at load. Each row
 *                    names a slot - any string, by the convention
 *                    owner.place ("app.toolbar") - and one of the
 *                    components you provide, which is placed wherever a
 *                    host's kui_slot declares that slot, with the slot's
 *                    props; kui_instance_slot says which slot it was. A
 *                    row naming a component you do not provide refuses
 *                    the load. Absent, or an empty array = you contribute
 *                    nothing.
 *   kui_ext_on_event One event of yours, payload borrowed for the call.
 *                    Raise your instance's events from inside it with
 *                    kui_emit, as often as the event deserves.
 *   kui_ext_free     Your state, at unload.
 *
 * On ELF and Mach-O you link against nothing: leave every kui_* symbol
 * undefined and let it resolve from the host executable at load, the way a
 * Lua C module resolves lua_*. That asks one thing of the *host*, which
 * crates/kui-ffi/build.rs does for this crate's examples: link with
 * -rdynamic / --export-dynamic, so that the kui_* symbols in its binary are
 * also in the dynamic symbol table the loader reads. The cbuild tool
 * builds your side.
 *
 * ON WINDOWS THAT IS NOT AVAILABLE, and you pick one of two shapes instead.
 * A DLL may not have an unresolved import: your plugin names the module each
 * kui_* comes from in its own import table, and takes that name from an
 * import library at link time. So either -
 *
 *   1. link against kui_ffi.dll.lib. Your plugin imports from kui_ffi.dll
 *      and loads into ANY host that ships it, which is the ordinary Windows
 *      plugin shape (a Python extension imports from python313.dll, not
 *      from python.exe). Prefer this one: it is the plugin you can compile
 *      once and hand to somebody. examples/c/features/slots/host.c loads a plugin built
 *      this way, and the cbuild tool builds it as target/<profile>/panel.dll.
 *
 *   2. link against the *host's* import library - the .lib link.exe writes
 *      beside an executable that exports something. kui-ffi's build.rs makes
 *      target/debug/examples/c_panel.lib for the example Rust host by
 *      handing link.exe a /DEF: naming all 135 kui_*; a host of your own
 *      exports them the same way and ships the .lib it gets. The plugin then
 *      loads into that host and no other, because an import library names
 *      the module it imports from. Use it when the host statically links
 *      kui-ffi and ships no DLL, which every Rust host does by default.
 *
 * Shape 1 puts two copies of this library in one process, and that is fine:
 * everything crossing the boundary does so through a pointer the host hands
 * over, and the one thing that used to live in a static - the answer sink -
 * rides on the event as of ABI 10 (see KuiReplySink). It was not fine
 * before ABI 10: every reply landed in the copy nobody was reading.
 *
 * The other Windows difference is below: a DLL exports nothing unless it
 * says so, which is what KUI_EXT_EXPORT on these eight declarations is for.
 * It is on the declarations rather than left to you, so a plugin that
 * includes this header and defines them the ordinary way is already
 * exported and your source stays the source that builds everywhere.
 */
typedef void (*KuiExtViewFn)(void *user, KuiCtx *ctx);
typedef void (*KuiExtEventFn)(void *user, const KuiEvent *ev);

#if defined(_WIN32)
#define KUI_EXT_EXPORT __declspec(dllexport)
#else
/* ELF and Mach-O export every non-static definition already. */
#define KUI_EXT_EXPORT
#endif

/* One row of kui_ext_contributions (ADR 0067): `component`, one you
 * provide, goes in the slot named `slot`, `order` placing it among the
 * slot's other contributions - lower first, ties in load order, 0 for no
 * preference. The strings are yours and must outlive the array, which a
 * static one does. */
typedef struct KuiContribution {
    KuiStr slot;
    KuiStr component;
    int32_t order;
} KuiContribution;

/* Share a loaded Lua interpreter under a new namespace with its own
 * components and contributions. Call on the owning context before running
 * the host. Both arrays are copied. NULL is valid only with count zero.
 * False on error (kui_ctx_extension_error). */
bool kui_ctx_share_extension(KuiCtx *ctx, KuiStr source, KuiStr namespace_,
                             const KuiStr *components, size_t component_count,
                             const KuiContribution *rows, size_t count);
/* Replace one loaded provider's contributions before placing slots.
 * An empty array removes all of them. Rows are copied. False on error
 * (kui_ctx_extension_error), leaving the old list intact. */
bool kui_ctx_set_contributions(KuiCtx *ctx, KuiStr namespace_,
                               const KuiContribution *rows, size_t count);
/* Number of placements a slot would make, without building any nodes. */
size_t kui_slot_contributors(KuiCtx *ctx, KuiStr name);

KUI_EXT_EXPORT uint32_t kui_ext_abi(void);
KUI_EXT_EXPORT const char *kui_ext_name(void);
KUI_EXT_EXPORT void *kui_ext_init(void);
KUI_EXT_EXPORT const KuiStr *kui_ext_components(size_t *count);
KUI_EXT_EXPORT const KuiContribution *kui_ext_contributions(size_t *count);
KUI_EXT_EXPORT void kui_ext_view(void *user, KuiCtx *ctx);
KUI_EXT_EXPORT void kui_ext_on_event(void *user, const KuiEvent *ev);
KUI_EXT_EXPORT void kui_ext_free(void *user);

/* The library's side of the same contract - what an extension calls.
 * Which component kui_ext_view is drawing an instance of, in your own
 * vocabulary - "root" for your view after the host's (false, out
 * untouched, on a context that is not an extension's); the namespace the
 * host loaded you under, which is what makes the full name
 * (`namespace/name`) and tells one load of you from another when a host
 * loads you twice; and the props the host placed the instance with (NULL
 * when it passed none). All borrowed for the duration of the call, like an
 * event's payload. */
bool kui_instance_name(KuiCtx *ctx, KuiStr *out);
bool kui_instance_namespace(KuiCtx *ctx, KuiStr *out);
const KuiValue *kui_instance_params(KuiCtx *ctx);
/* The contribution slot this instance was placed in (ADR 0067): the name
 * the host's kui_slot declared, so one component contributed to two slots
 * can draw for each. False, out untouched, for an instance a host placed
 * by name with kui_component, and on a context that is not an extension's.
 * Borrowed for the call, like the name. */
bool kui_instance_slot(KuiCtx *ctx, KuiStr *out);
/* One of your component's events, from inside kui_ext_on_event (ADR
 * 0060): prop names the event prop the host passed its message in
 * (onSelect or on_select - either finds the host's), fields what rides
 * with it under the prop's field (NULL for nothing; you keep it). Whoever
 * placed the instance hears its own message, about the instance the event
 * came from. It is the one way an extension speaks (ADR 0067); outside the
 * callback, or with an event that is not the one in progress, it does
 * nothing and returns false. */
bool kui_emit(const KuiEvent *ev, KuiStr prop, const KuiValue *fields);
/* Where the host's children of `group` go, from inside a component's
 * kui_ext_view (ADR 0060); empty for the unnamed group. Once per group;
 * elsewhere it builds nothing and raises children-misplaced. */
void kui_children(KuiCtx *ctx, KuiStr group);

/* A component an extension provides, placed at the cursor (ADR 0060, ADR
 * 0067): name is namespace/component - "namespace/root" is that
 * extension's view, drawn fresh every frame; props (borrowed, NULL for
 * none) is what its fill reads - "key" keys the instance (a string by
 * name; an integer by data index, as kui_open_indexed, so a list's rows
 * keep their instances as the list shifts; backlog F279), "fresh": true
 * asks every frame, and its on* entries are the messages its events arrive
 * as. children builds your own children where the component asks, with a
 * context borrowing the frame for the call and the group (empty for the
 * unnamed one); NULL for none. Every placement keeps what its fill did,
 * and the next at the same key with the same props pushes it again without
 * asking the extension while nothing it read moved; a fill that declared
 * something of the frame beyond its nodes (a title, a window, a frame
 * asked for, a devtools tab, a cells grid), or whose view failed, is kept
 * as not replayable. Returns how it was filled, a KUI_FILL_* code. */
#define KUI_FILL_NONE (-1)          /* nothing provides it, or outside a frame */
#define KUI_FILL_REPLAYED 0         /* last frame's nodes, pushed again; the extension not asked */
#define KUI_FILL_NOT_KEPT 1         /* nothing kept: its first frame, fresh, a root, or a frame skipped it */
#define KUI_FILL_PARAMS 2           /* the props differ from the kept fill's */
#define KUI_FILL_READS 3            /* a fact of the frame the fill read has moved */
#define KUI_FILL_NOT_REPLAYABLE 4   /* it declared of the frame, drew what the journal does not know, or failed */
#define KUI_FILL_HEARD 6            /* the instance heard one of its own events since it was filled */
typedef void (*KuiChildrenFn)(void *user, KuiCtx *ctx, KuiStr group);
int32_t kui_component(KuiCtx *ctx, KuiStr name, const KuiValue *props,
                      KuiChildrenFn children, void *user);

/* A part of the view built once and pushed again while `deps` hold
 * (backlog F285): body(user, ctx) builds it, with a context borrowing the
 * frame for the call, and every frame after, placed at the same label
 * with equal deps (borrowed; NULL for none) and nothing it read of the
 * frame moved (a hover it asked about, a scroll, the theme), what it
 * built is pushed again without calling body. deps is everything body
 * reads that kui does not see - your model's numbers, the strings it
 * formats; leave one out and it draws stale. The nodes are your view's
 * own: their events are yours, their labels found by kui_key_of. A memo
 * inside a memo is kept on its own. Returns a KUI_FILL_* code,
 * KUI_FILL_REPLAYED when body was not called; outside a frame nothing is
 * built and it answers KUI_FILL_NOT_KEPT. kui_memo_indexed keys it by a
 * data index, as kui_open_indexed keys a node.
 *
 *   static void fleet(void *user, KuiCtx *ui) { ...build from (Game *)user... }
 *   KuiValue *deps = kui_value_int(game.fleet_rev);
 *   kui_memo(ui, KUI_STR("fleet"), deps, fleet, &game);
 *   kui_value_free(deps);
 */
int32_t kui_memo(KuiCtx *ctx, KuiStr label, const KuiValue *deps, KuiViewFn body, void *user);
int32_t kui_memo_indexed(KuiCtx *ctx, uint64_t index, const KuiValue *deps, KuiViewFn body,
                         void *user);

/* A contribution slot, declared at the cursor (ADR 0067): every component
 * the loaded extensions contribute to `name` (kui_ext_contributions, a
 * script's `contributes`) is placed here as siblings by ascending `order`.
 * Ties follow load order. The slot has no box, so wrap the call in one if
 * you want one. The name is a space of its own, never read as
 * namespace/component: any string, by the convention owner.place, owner
 * the declarer's stable name. Each contribution is an instance keyed by
 * the slot ("key" in props, else the name), its provider and its
 * component, so loading or dropping a plugin leaves the others' focus and
 * scroll where they were; each is replayed like any placement. props
 * (borrowed, NULL for none) reach every contributor, and their on* entries
 * are the messages the contributions' events arrive as, KuiEvent.from
 * naming the provider. No children. Returns how many were placed: 0 when
 * nothing contributes, or outside a frame - and never a warning, since
 * whether a slot is drawn at all is your call. */
size_t kui_slot(KuiCtx *ctx, KuiStr name, const KuiValue *props);

#ifdef __cplusplus
}
#endif

#endif /* KUI_H */
