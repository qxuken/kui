/* kui_glfw.h's and kui_sdl3.h's pointer halves (F265) and SDL composition
 * (F271), checked:
 * on events made by hand, a click lands on its button, a double and a
 * triple click select a word and a line, a wheel's notch moves the
 * scroller under it - and the next one stays with that scroller until a
 * pause or the pointer moving begins another gesture - and the pointer
 * leaving the window is kui's to know.
 *
 * Nothing here calls GLFW or SDL, so neither is linked: KUI_GLFW_TIME()
 * reads this file's clock, and kui_glfw_install's chaining is run on the
 * callbacks it would set, found by a window that is only an address -
 * glfwSet*Callback handing back the host's callback is GLFW's half, which
 * takes a GLFW and a window. A header whose library is not installed is
 * skipped and said to be. */
#include "../common.h"

/* The clock the GLFW helpers read, in seconds. */
static double now_s = 1.0;
#define KUI_GLFW_TIME() now_s

#if defined(__has_include)
#if __has_include(<GLFW/glfw3.h>)
#include <GLFW/glfw3.h>
#include "kui_glfw.h"
#define HAVE_GLFW 1
#endif
#if __has_include(<SDL3/SDL.h>)
#include <SDL3/SDL.h>
/* Record the candidate area without opening a window. */
static SDL_Rect area;
static int area_cursor;
static bool set_area(SDL_Window *window, const SDL_Rect *rect, int cursor) {
    (void)window;
    area = rect ? *rect : (SDL_Rect){0};
    area_cursor = cursor;
    return true;
}
#define SDL_SetTextInputArea set_area
#define SDL_GetWindowID(window) ((SDL_WindowID)7)
#include "kui_sdl3.h"
#undef SDL_GetWindowID
#undef SDL_SetTextInputArea
#define HAVE_SDL3 1
#endif
#endif

#if defined(HAVE_GLFW) || defined(HAVE_SDL3)
static uint64_t edit, outer, inner;
static float frame_scale = 1;

/* A button "go" at the top (0..24), an editor holding "hello world" under
 * it (24..48), and under that a scroller (48..148) whose first child is a
 * smaller scroller (48..108) that moves 40 px. */
static void frame(KuiCtx *ui) {
    KUI_FRAME(ui, 400, 400, frame_scale) {
        KUI_BOX_CLICK(ui, "go", "go", .width = {KUI_FIXED, 80}, .height = {KUI_FIXED, 24},
                      .label = KUI_STR("go")) {}
        KuiSpec field = {.width = {KUI_FIXED, 200}, .height = {KUI_FIXED, 24}, .label = KUI_STR("name")};
        edit = kui_text_edit(ui, KUI_STR("name"), KUI_STR("hello world"), NULL, 0, &field);
        KUI_BOX_KEY(ui, &outer, "outer", .width = {KUI_FIXED, 200}, .height = {KUI_FIXED, 100},
                    .overflow = KUI_SCROLL_Y) {
            KUI_BOX_KEY(ui, &inner, "inner", .width = {KUI_FIXED, 180}, .height = {KUI_FIXED, 60},
                        .overflow = KUI_SCROLL_Y) {
                KUI_BOX(ui, .width = {KUI_FIXED, 180}, .height = {KUI_FIXED, 100}) {}
            }
            KUI_BOX(ui, .width = {KUI_FIXED, 180}, .height = {KUI_FIXED, 400}) {}
        }
    }
}

/* Drains the queue; how many clicks said "go". */
static int clicks_on_go(KuiCtx *ui) {
    int n = 0;
    KuiEvent ev = KUI_EVENT_INIT;
    while (kui_poll_event(ui, &ev)) {
        KuiStr msg = {0};
        if (ev_is(&ev, "click") && kui_event_message(&ev, &msg) && kui_str_eq(msg, "go")) n++;
    }
    return n;
}

/* The editor's selection, as byte offsets; `to` below `from` asks only
 * that it be empty (a caret). */
static bool selected(KuiCtx *ui, uint32_t from, uint32_t to) {
    frame(ui);
    KuiAccessNode nodes[64];
    size_t n = kui_access_tree(ui, nodes, 64);
    for (size_t i = 0; i < n && i < 64; i++) {
        if (nodes[i].key != edit) continue;
        if (to < from) return nodes[i].selection_start == nodes[i].selection_end;
        return nodes[i].selection_start == from && nodes[i].selection_end == to;
    }
    return false;
}

/* A scroller's y offset after a frame. */
static float offset(KuiCtx *ui, uint64_t key) {
    frame(ui);
    float x = 0, y = 0;
    kui_scroll_offset(ui, key, &x, &y);
    return y;
}

static KuiCtx *fresh(void) {
    KuiCtx *ui = kui_ctx_new();
    kui_set_smooth_wheel(ui, false); /* a notch lands at once, not over frames */
    frame(ui);
    frame(ui);
    return ui;
}

#if defined(HAVE_GLFW) && defined(HAVE_SDL3)
/* Replay the same continuous Wayland axis at 1x and 2x. winit converts to
 * physical pixels and the native runner divides by the window scale.
 * Both callback libraries expose continuous motion in tenths. */
static void wayland_checks(float scale, bool hints) {
    frame_scale = scale;
    KuiCtx *native = fresh(), *a = fresh(), *b = fresh();
    KuiGlfw g = {.ctx = a, .wayland = true};
    KuiSdl3 s = {.ctx = b, .wayland = true};
    kui_input_cursor(native, 50, 65);
    kui_glfw_cursor(&g, 50, 65);
    SDL_MouseMotionEvent cursor = {.x = 50, .y = 65};
    kui_sdl3_cursor(&s, &cursor);
    const float motion[] = {-5, -10, -8};
    for (size_t i = 0; i < sizeof motion / sizeof *motion; i++) {
        float physical = motion[i] * scale;
        float points = physical / scale;
        if (hints) {
            kui_glfw_next_scroll(&g, 10, i == 0);
            kui_sdl3_next_scroll(&s, 10, i == 0);
        }
        kui_input_scroll_gesture(native, 0, points, i == 0);
        now_s += 0.01;
        kui_glfw_scroll(&g, 0, points / 10.0);
        SDL_MouseWheelEvent ev = {.y = points / 10, .timestamp = 1000000000 + i * 10000000};
        kui_sdl3_scroll(&s, &ev);
        float expected = offset(native, inner);
        check(offset(a, inner) == expected && offset(b, inner) == expected,
              "Wayland swipe distance matches the runner at each step");
    }
    check(offset(native, inner) == 23, "Wayland: scale once, not once per adapter");
    /* Move during momentum. With no new contact metadata the next
     * whole delta also sticks to the inner list until the gap. */
    kui_glfw_cursor(&g, 50, 130);
    cursor.y = 130;
    kui_sdl3_cursor(&s, &cursor);
    for (int i = 0; i < 3; ++i) {
        if (hints) {
            kui_glfw_next_scroll(&g, 10, i == 1);
            kui_sdl3_next_scroll(&s, 10, i == 1);
        }
        now_s += 0.01;
        SDL_MouseWheelEvent ev = {.y = i == 0 ? -0.5f : i == 1 ? 0 : -1,
                                  .timestamp = 1030000000 + i * 10000000};
        if (ev.y || hints) {
            kui_glfw_scroll(&g, 0, ev.y);
            kui_sdl3_scroll(&s, &ev);
        }
        check(!g.scroll_known && !s.scroll_known, "a hint expires even on a zero-delta contact");
    }
    float inside = hints ? 28 : 38, outside = hints ? 10 : 0;
    check(offset(a, inner) == inside && offset(b, inner) == inside &&
          offset(a, outer) == outside && offset(b, outer) == outside,
          "new contact during momentum needs metadata to change the target");
    now_s += 0.5;
    if (hints) {
        kui_glfw_next_scroll(&g, 0, false);
        kui_sdl3_next_scroll(&s, 0, false);
    }
    kui_glfw_scroll(&g, 0, -1);
    SDL_MouseWheelEvent notch = {.y = -1, .timestamp = 1550000000};
    kui_sdl3_scroll(&s, &notch);
    check(offset(a, outer) == outside + 48 && offset(b, outer) == outside + 48,
          "a wheel notch after a pause moves 48 points at either scale");
    frame_scale = 1;
    kui_ctx_free(native);
    kui_ctx_free(a);
    kui_ctx_free(b);
}
#endif
#endif

#ifdef HAVE_GLFW
static int host_buttons, host_cursors;
static void host_button(GLFWwindow *w, int button, int action, int mods) {
    (void)w, (void)button, (void)action, (void)mods;
    host_buttons++;
}
static void host_cursor(GLFWwindow *w, double x, double y) {
    (void)w, (void)x, (void)y;
    host_cursors++;
}

static void glfw_checks(void) {
    KuiCtx *ui = fresh();
    KuiGlfw g = {.ctx = ui};

    /* A known swipe begins with a whole delta. Its glide must stay on
     * the inner list, even after the pointer moves to the outer one. */
    kui_glfw_cursor(&g, 50, 65);
    kui_glfw_next_scroll(&g, 10, true);
    kui_glfw_scroll(&g, 0, -1);
    check(offset(ui, inner) == 10, "glfw: whole first delta is ten points");
    kui_glfw_cursor(&g, 50, 130);
    now_s += 0.01;
    kui_glfw_next_scroll(&g, 10, false);
    kui_glfw_scroll(&g, 0, -1);
    check(offset(ui, inner) == 20 && offset(ui, outer) == 0, "glfw: momentum keeps the target");
    /* A new contact can have no movement. Keep its boundary for the
     * first nonzero event and choose the axis afresh. */
    now_s += 0.01;
    kui_glfw_next_scroll(&g, 10, true);
    kui_glfw_scroll(&g, 0, 0);
    check(g.scroll_owed && !g.lock_live, "glfw: contact resets axis before movement");
    now_s += 0.01;
    kui_glfw_next_scroll(&g, 1, false);
    kui_glfw_scroll(&g, 0, -7);
    check(offset(ui, inner) == 20 && offset(ui, outer) == 7, "glfw: new finger interrupts momentum");
    kui_ctx_free(ui);
    ui = fresh();
    g = (KuiGlfw){.ctx = ui};

    /* A move, a press and a release: the button's click. */
    kui_glfw_cursor(&g, 40, 12);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    check(clicks_on_go(ui) == 1, "glfw: a press and release on the button click it");
    frame(ui);

    /* Two presses 0.1 s apart on the editor's first word: a double click,
     * the word; a third, the line; one after a pause, a single again. */
    kui_glfw_cursor(&g, 10, 36);
    now_s = 2.0;
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    now_s = 2.1;
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    check(g.clicks == 2 && selected(ui, 0, 5), "glfw: a double click counts 2 and selects the word");
    now_s = 2.2;
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    check(g.clicks == 3 && selected(ui, 0, 11), "glfw: a triple click counts 3 and selects the line");
    now_s = 3.0;
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    check(g.clicks == 1, "glfw: a press after a pause counts 1");
    now_s = 3.1;
    kui_glfw_cursor(&g, 30, 36);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    check(g.clicks == 1, "glfw: a press 20 px from the last counts 1");
    /* Off the editor, whose context menu would take the pointer. */
    kui_glfw_cursor(&g, 300, 300);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_RIGHT, GLFW_PRESS, 0);
    kui_glfw_button(&g, GLFW_MOUSE_BUTTON_RIGHT, GLFW_RELEASE, 0);
    check(g.clicks == 1 && g.click_x == 30, "glfw: another button counts nothing");
    clicks_on_go(ui);

    /* A notch over the inner scroller moves it to its limit; the next,
     * in the same gesture, stays with it; one after a pause begins a
     * gesture there, at its limit, which passes to the outer one. */
    kui_glfw_cursor(&g, 50, 60);
    frame(ui);
    now_s = 4.0;
    kui_glfw_scroll(&g, 0, -1);
    check(offset(ui, inner) == 40 && offset(ui, outer) == 0, "glfw: a notch moves the scroller under it");
    now_s = 4.05;
    kui_glfw_scroll(&g, 0, -1);
    check(offset(ui, inner) == 40 && offset(ui, outer) == 0, "glfw: a notch with no pause stays with its scroller");
    now_s = 4.5;
    kui_glfw_scroll(&g, 0, -1);
    check(offset(ui, outer) == 48, "glfw: after a pause the notch begins a gesture of its own");
    /* Back up, no pause: the outer scroller, latched - unless the pointer
     * moved, which begins a gesture at the inner one, which can go up. */
    now_s = 4.52;
    /* The outer notch moved the inner bottom to y=60; aim inside it. */
    kui_glfw_cursor(&g, 51, 55);
    now_s = 4.55;
    kui_glfw_scroll(&g, 0, 1);
    check(offset(ui, inner) == 0 && offset(ui, outer) == 48, "glfw: the pointer moving begins a wheel's gesture");
#if defined(__APPLE__)
    /* macOS: a delta with a fraction is a trackpad's points over 10, and a
     * whole one in its gesture is too. */
    now_s = 5.0;
    kui_glfw_scroll(&g, 0, -0.5);
    check(offset(ui, inner) == 5, "glfw: a fraction on macOS is a swipe's points");
    now_s = 5.01;
    kui_glfw_scroll(&g, 0, -1);
    check(offset(ui, inner) == 15, "glfw: and a whole delta in the swipe is points too");
#endif

    /* Leaving the window, and coming back. */
    kui_glfw_cursor(&g, 40, 12);
    frame(ui);
    check(kui_pointer_wants(ui), "glfw: the pointer over the button is the UI's");
    kui_glfw_enter(&g, 0);
    frame(ui);
    check(!kui_pointer_wants(ui), "glfw: leaving the window, it is no longer");
    kui_glfw_enter(&g, 1);
    kui_glfw_cursor(&g, 40, 12);
    frame(ui);
    check(kui_pointer_wants(ui), "glfw: back over the button, it is again");
    clicks_on_go(ui);

    /* kui_glfw_install's callbacks: each finds its state by the window and
     * calls the host's callback before kui. */
    static char window_a, window_b;
    GLFWwindow *wa = (GLFWwindow *)(void *)&window_a, *wb = (GLFWwindow *)(void *)&window_b;
    KuiGlfw a = {.ctx = ui, .prev_button = host_button, .prev_cursor = host_cursor};
    KuiGlfw b = {.ctx = ui};
    kui_glfw__link(&a, wa);
    kui_glfw__link(&b, wb);
    check(kui_glfw__find(wa) == &a && kui_glfw__find(wb) == &b, "glfw: each window finds its own state");
    kui_glfw__on_cursor(wa, 40, 12);
    kui_glfw__on_button(wa, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw__on_button(wa, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    check(host_cursors == 1 && host_buttons == 2, "glfw: the host's callbacks still fire");
    check(clicks_on_go(ui) == 1, "glfw: and kui hears the click after them");
    kui_glfw__on_button(wb, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    kui_glfw__on_button(wb, GLFW_MOUSE_BUTTON_LEFT, GLFW_RELEASE, 0);
    check(host_buttons == 2, "glfw: another window's callbacks chain to its own");
    kui_glfw__unlink(&a);
    check(kui_glfw__find(wa) == NULL && kui_glfw__find(wb) == &b && a.window == NULL,
          "glfw: an uninstalled window is forgotten, the others kept");
    kui_glfw__on_button(wa, GLFW_MOUSE_BUTTON_LEFT, GLFW_PRESS, 0);
    check(host_buttons == 2, "glfw: and its callbacks do nothing");
    kui_glfw__unlink(&b);
    kui_ctx_free(ui);
}
#endif

#ifdef HAVE_SDL3
static SDL_Event motion(float x, float y) {
    SDL_Event e = {0};
    e.type = SDL_EVENT_MOUSE_MOTION;
    e.motion.x = x;
    e.motion.y = y;
    return e;
}

static SDL_Event button(uint8_t which, bool down, uint8_t clicks, float x, float y) {
    SDL_Event e = {0};
    e.type = down ? SDL_EVENT_MOUSE_BUTTON_DOWN : SDL_EVENT_MOUSE_BUTTON_UP;
    e.button.button = which;
    e.button.down = down;
    e.button.clicks = clicks;
    e.button.x = x;
    e.button.y = y;
    return e;
}

static SDL_Event wheel(float y, double at) {
    SDL_Event e = {0};
    e.type = SDL_EVENT_MOUSE_WHEEL;
    e.wheel.y = y;
    e.wheel.timestamp = (Uint64)(at * 1e9);
    return e;
}

/* A press and release of the left button with SDL's count. */
static bool sdl_click(KuiSdl3 *s, uint8_t clicks, float x, float y) {
    SDL_Event down = button(SDL_BUTTON_LEFT, true, clicks, x, y), up = button(SDL_BUTTON_LEFT, false, clicks, x, y);
    bool pressed = kui_sdl3_event(s, &down);
    bool released = kui_sdl3_event(s, &up);
    return pressed && released;
}

/* A custom editor receives the composition and both byte offsets. */
static void sdl3_ime_checks(void) {
    KuiCtx *ui = kui_ctx_new();
    KuiSdl3 s = {.ctx = ui, .window = 7};
    KuiSpec keys = {.focusable = 1, .role = KUI_ROLE_GROUP, .label = KUI_STR("keys")};
    kui_frame_begin(ui, 200, 100, 1);
    uint64_t sink = kui_open_with(ui, KUI_STR("keys"), &keys, NULL, NULL, kui_value_str(KUI_STR("keys")), NULL);
    kui_close(ui);
    kui_frame_finish(ui);
    kui_focus(ui, sink);
    SDL_Event edit_event = {0};
    edit_event.type = SDL_EVENT_TEXT_EDITING;
    edit_event.edit.windowID = 8;
    edit_event.edit.text = "a🌍日本";
    edit_event.edit.start = 2;
    edit_event.edit.length = 1;
    check(!kui_sdl3_event(&s, &edit_event), "sdl3: ignore composition in another window");
    edit_event.edit.windowID = 7;
    check(kui_sdl3_event(&s, &edit_event), "sdl3: forward composition");
    SDL_Event commit = {0};
    commit.type = SDL_EVENT_TEXT_INPUT;
    commit.text.windowID = 8;
    commit.text.text = "日";
    check(!kui_sdl3_event(&s, &commit), "sdl3: ignore a commit in another window");
    commit.text.windowID = 7;
    check(kui_sdl3_event(&s, &commit), "sdl3: forward the commit");
    commit.text.text = "a";
    kui_sdl3_event(&s, &commit); /* Ordinary typing after a commit has no separate sink event. */
    KuiEvent ev = KUI_EVENT_INIT;
    int preedits = 0, commits = 0;
    while (kui_poll_event(ui, &ev)) {
        const KuiValue *data = kui_event_data(&ev);
        KuiStr text = {0};
        if (ev_is(&ev, "preedit")) {
            preedits++;
            const KuiValue *range = kui_value_get(data, KUI_STR("cursor"));
            int64_t start, end;
            check(kui_value_as_str(kui_value_get(data, KUI_STR("text")), &text) && kui_str_eq(text, "a🌍日本")
                      && kui_value_as_int(kui_value_at(range, 0), &start) && start == 5
                      && kui_value_as_int(kui_value_at(range, 1), &end) && end == 8,
                  "sdl3: composition selection in UTF-8 bytes");
        } else if (ev_is(&ev, "text")) {
            commits++;
            check(kui_value_as_str(kui_value_get(data, KUI_STR("text")), &text) && kui_str_eq(text, "日"),
                  "sdl3: the committed text reaches the sink");
        }
    }
    check(preedits == 1 && commits == 1, "sdl3: one composition and one commit");

    /* Cocoa and Windows clear the preview just before the commit. */
    SDL_Event clear = edit_event;
    clear.edit.text = "";
    kui_sdl3_event(&s, &edit_event);
    kui_sdl3_event(&s, &clear);
    commit.text.text = "日";
    kui_sdl3_event(&s, &commit);
    commits = 0;
    while (kui_poll_event(ui, &ev)) commits += ev_is(&ev, "text");
    check(commits == 1, "sdl3: a final empty preview preserves the commit");

    /* A new key after cancellation is ordinary typing again. */
    SDL_Event key = {0};
    key.type = SDL_EVENT_KEY_DOWN;
    key.key.windowID = 7;
    key.key.scancode = SDL_SCANCODE_A;
    key.key.key = SDLK_A;
    key.key.down = true;
    kui_sdl3_event(&s, &edit_event);
    kui_sdl3_event(&s, &clear);
    kui_sdl3_event(&s, &key);
    commit.text.text = "a";
    kui_sdl3_event(&s, &commit);
    SDL_Event blur = {0};
    blur.type = SDL_EVENT_WINDOW_FOCUS_LOST;
    blur.window.windowID = 8;
    kui_sdl3_event(&s, &edit_event);
    check(!kui_sdl3_event(&s, &blur), "sdl3: another window losing focus leaves composition alone");
    blur.window.windowID = 7;
    check(kui_sdl3_event(&s, &blur), "sdl3: losing focus cancels composition");
    kui_sdl3_event(&s, &commit);
    int clears = 0;
    commits = 0;
    while (kui_poll_event(ui, &ev)) {
        KuiStr text = {0};
        if (ev_is(&ev, "preedit") && kui_value_as_str(kui_value_get(kui_event_data(&ev), KUI_STR("text")), &text)
            && text.len == 0) clears++;
        commits += ev_is(&ev, "text");
    }
    check(clears == 2 && commits == 0, "sdl3: explicit and focus-loss cancellation leave no pending commit");
    kui_ctx_free(ui);
}

static void sdl3_checks(void) {
    {
        KuiCtx *ui = fresh();
        KuiSdl3 s = {.ctx = ui, .wayland = true};
        SDL_Event e = motion(50, 65);
        kui_sdl3_event(&s, &e);
        SDL_MouseWheelEvent swipe = {.timestamp = 1000000000, .y = -0.5f};
        kui_sdl3_scroll(&s, &swipe);
        check(offset(ui, inner) == 5, "sdl3: Wayland continuous scroll restores window points");
        swipe.timestamp += 10000000;
        swipe.y = -1;
        kui_sdl3_scroll(&s, &swipe);
        check(offset(ui, inner) == 15, "sdl3: whole delta continues a swipe");
        e = motion(50, 130);
        kui_sdl3_event(&s, &e);
        s.coord_scale = 2;
        kui_sdl3_next_scroll(&s, 10, true);
        kui_sdl3_scroll(&s, &swipe);
        check(offset(ui, outer) == 5, "sdl3: new contact retargets at the host scale");
        kui_sdl3_next_scroll(&s, 0, false);
        kui_sdl3_scroll(&s, &swipe);
        check(offset(ui, outer) == 53, "sdl3: explicit notch stays a line regardless of scale");
        kui_ctx_free(ui);
    }
    KuiCtx *ui = fresh();
    KuiSdl3 s = {.ctx = ui};
    static char window;
    SDL_Window *w = (SDL_Window *)(void *)&window;
    area.w = 3;
    check(kui_sdl3_set_text_input_area(&s, w) && area.w == 0, "sdl3: clear the IME area without a caret");

    SDL_Event e = motion(40, 12);
    check(kui_sdl3_event(&s, &e), "sdl3: a motion is forwarded");
    check(sdl_click(&s, 1, 40, 12) && clicks_on_go(ui) == 1, "sdl3: a press and release on the button click it");
    frame(ui);

    /* SDL's count: 2 a word, 3 the line, 4 round to a caret. */
    e = motion(10, 36);
    kui_sdl3_event(&s, &e);
    sdl_click(&s, 1, 10, 36);
    sdl_click(&s, 2, 10, 36);
    check(selected(ui, 0, 5), "sdl3: SDL's double click selects the word");
    sdl_click(&s, 3, 10, 36);
    check(selected(ui, 0, 11), "sdl3: its triple click the line");
    sdl_click(&s, 4, 10, 36);
    check(selected(ui, 1, 0), "sdl3: and a fourth is a single click, a caret");
    clicks_on_go(ui);

    /* The wheel, by the events' timestamps. */
    e = motion(50, 60);
    kui_sdl3_event(&s, &e);
    frame(ui);
    e = wheel(-1, 10.0);
    check(kui_sdl3_event(&s, &e) && offset(ui, inner) == 40, "sdl3: a notch moves the scroller under it");
    e = wheel(-1, 10.05);
    kui_sdl3_event(&s, &e);
    check(offset(ui, inner) == 40 && offset(ui, outer) == 0, "sdl3: a notch with no pause stays with its scroller");
    e = wheel(-1, 10.5);
    kui_sdl3_event(&s, &e);
    check(offset(ui, outer) == 48, "sdl3: after a pause the notch begins a gesture of its own");

    /* Leaving the window, and coming back. */
    e = motion(40, 12);
    kui_sdl3_event(&s, &e);
    frame(ui);
    check(kui_pointer_wants(ui), "sdl3: the pointer over the button is the UI's");
    SDL_Event leave = {0};
    leave.type = SDL_EVENT_WINDOW_MOUSE_LEAVE;
    check(kui_sdl3_event(&s, &leave), "sdl3: the pointer leaving is forwarded");
    frame(ui);
    check(!kui_pointer_wants(ui), "sdl3: leaving the window, it is no longer the UI's");
    SDL_Event enter = leave;
    enter.type = SDL_EVENT_WINDOW_MOUSE_ENTER;
    kui_sdl3_event(&s, &enter);
    kui_sdl3_event(&s, &e);
    frame(ui);
    check(kui_pointer_wants(ui), "sdl3: back over the button, it is again");

    /* Keys and text go the same way; what it does not know, and another
     * window's events, it says it did not take. */
    kui_focus(ui, edit);
    frame(ui);
    SDL_Event key = {0};
    key.type = SDL_EVENT_KEY_DOWN;
    key.key.scancode = SDL_SCANCODE_END;
    key.key.key = SDLK_END;
    key.key.down = true;
    SDL_Event text = {0};
    text.type = SDL_EVENT_TEXT_INPUT;
    text.text.text = "!";
    check(kui_sdl3_event(&s, &key) && kui_sdl3_event(&s, &text), "sdl3: a key and its text are forwarded");
    KuiStr typed = {0};
    check(kui_edit_text(ui, edit, &typed) && typed.len == 12 && memcmp(typed.ptr, "hello world!", 12) == 0,
          "sdl3: End, then the text typed at the end");
    frame(ui);
    s.coord_scale = 2;
    KuiCaretRect caret = KUI_CARET_RECT_INIT;
    check(kui_ime_rect(ui, &caret) && kui_sdl3_set_text_input_area(&s, w)
              && area.x == (int)(caret.x * 2) && area.y == (int)(caret.y * 2)
              && area.w >= 1 && area.h == (int)(caret.h * 2) && area_cursor == 0,
          "sdl3: candidate area in window units, cursor relative to the caret");
    int before = area.x;
    SDL_Event pre = {0};
    pre.type = SDL_EVENT_TEXT_EDITING;
    pre.edit.text = "abc";
    pre.edit.start = -1;
    pre.edit.length = -1;
    kui_sdl3_event(&s, &pre);
    frame(ui);
    check(kui_sdl3_set_text_input_area(&s, w) && area.x > before,
          "sdl3: an unreported cursor goes to the end of the composition");
    pre.edit.text = "";
    kui_sdl3_event(&s, &pre);
    frame(ui);
    check(kui_sdl3_set_text_input_area(&s, w) && area.x == before
              && kui_edit_text(ui, edit, &typed) && kui_str_eq(typed, "hello world!"),
          "sdl3: empty preedit cancels without changing the text");
    /* Cocoa selects the converted word. Anchor candidates at its start
     * until SDL clears the preview and sends the committed text. */
    pre.edit.text = "日本";
    pre.edit.start = 0;
    pre.edit.length = 2;
    kui_sdl3_event(&s, &pre);
    frame(ui);
    check(kui_sdl3_set_text_input_area(&s, w) && area.x == before
              && kui_edit_text(ui, edit, &typed) && kui_str_eq(typed, "hello world!"),
          "sdl3: selected Japanese preview anchors candidates without committing");
    pre.edit.text = "";
    kui_sdl3_event(&s, &pre);
    text.text.text = "日本";
    kui_sdl3_event(&s, &text);
    frame(ui);
    check(kui_sdl3_set_text_input_area(&s, w) && area.x > before
              && kui_edit_text(ui, edit, &typed) && kui_str_eq(typed, "hello world!日本"),
          "sdl3: the commit advances the caret and inserts the word exactly once");
    SDL_Event quit = {0};
    quit.type = SDL_EVENT_QUIT;
    check(!kui_sdl3_event(&s, &quit), "sdl3: an event it does not forward is not taken");
    s.window = 7;
    e = motion(40, 12);
    e.motion.windowID = 8;
    check(!kui_sdl3_event(&s, &e), "sdl3: nor is another window's");
    e.motion.windowID = 7;
    check(kui_sdl3_event(&s, &e), "sdl3: its own window's is");
    clicks_on_go(ui);
    kui_ctx_free(ui);
}
#endif

int main(void) {
    if (!abi_ok()) return 1;
#if defined(HAVE_GLFW) && defined(HAVE_SDL3)
    for (int scale = 1; scale <= 2; ++scale) {
        wayland_checks((float)scale, false);
        wayland_checks((float)scale, true);
    }
#endif
    int ran = 0;
#ifdef HAVE_GLFW
    ran++;
    glfw_checks();
#else
    printf("pointer: no <GLFW/glfw3.h>; kui_glfw.h not checked\n");
#endif
#ifdef HAVE_SDL3
    ran++;
    sdl3_checks();
    sdl3_ime_checks();
#else
    printf("pointer: no <SDL3/SDL.h>; kui_sdl3.h not checked\n");
#endif
    if (fails) {
        fprintf(stderr, "pointer: %d check(s) failed\n", fails);
        return 1;
    }
    printf("pointer: %d of 2 headers checked OK\n", ran);
    return 0;
}
