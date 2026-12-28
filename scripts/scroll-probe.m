// F272. Build instructions and expected results in ADR 0038.
// Replay by default. --live only observes scrolls inside this app's own view.
#import <AppKit/AppKit.h>
#include "../examples/c/common.h"
#include <GLFW/glfw3.h>
#include <SDL3/SDL.h>
static double seconds;
#define KUI_GLFW_TIME() seconds
#include "kui_glfw.h"
#include "kui_sdl3.h"

typedef struct {
    KuiGlfw glfw;
    KuiSdl3 sdl;
} Pair;
static Pair hosts[2]; // callback alone, callback plus metadata
static KuiCtx *reference;
static bool firstMovement;
static double previousTime;
static NSPoint previousCursor;
static bool previousPrecise;
static float scale, initial;
static uint64_t inner, outer;

static void frame(KuiCtx *ui) {
    KUI_FRAME(ui, 480, 260, scale) {
        KUI_BOX_KEY(ui, &outer, "outer", .width = {KUI_FIXED, 480}, .height = {KUI_FIXED, 260},
                    .overflow = KUI_SCROLL_Y) {
            KUI_BOX_KEY(ui, &inner, "inner", .width = {KUI_FIXED, 240}, .height = {KUI_FIXED, 260 + 2 * initial},
                        .overflow = KUI_SCROLL_Y) {
                KUI_BOX(ui, .height = {KUI_FIXED, 20000}) {}
            }
            KUI_BOX(ui, .height = {KUI_FIXED, 10000}) {}
        }
    }
}

static KuiCtx *fresh(float start) {
    KuiCtx *ui = kui_ctx_new();
    kui_set_smooth_wheel(ui, false);
    frame(ui);
    kui_set_scroll(ui, inner, 0, start);
    kui_set_scroll(ui, outer, 0, start);
    frame(ui);
    return ui;
}

static void reset(float backing, float start) {
    initial = start;
    scale = backing;
    if (reference) kui_ctx_free(reference);
    reference = scale ? fresh(start) : NULL;
    firstMovement = true;
    for (int i = 0; i < 2; i++) {
        Pair *p = &hosts[i];
        if (p->glfw.ctx) {
            kui_ctx_free(p->glfw.ctx);
            kui_ctx_free(p->sdl.ctx);
        }
        *p = (Pair){0};
        if (!scale) continue;
        p->glfw.ctx = fresh(start);
        p->sdl.ctx = fresh(start);
    }
}

static float offset(KuiCtx *ui, uint64_t key) {
    float x, y;
    kui_scroll_offset(ui, key, &x, &y);
    return y;
}

// Replay Cocoa's vertical callback conversions. A zero-delta Began has
// to reach the hinted path explicitly because GLFW drops that callback.
static void scroll(NSEvent *e, float x, float y) {
    bool precise = e.hasPreciseScrollingDeltas, down = e.phase == NSEventPhaseBegan;
    // Feed the same vertical motion directly into the core for comparison.
    // winit uses physical pixels for precise deltas and raw lines otherwise.
    // The runner divides the former by the window scale.
    kui_input_cursor(reference, x, y);
    firstMovement |= down || precise != previousPrecise || seconds - previousTime > 0.2 ||
        (!precise && (x != previousCursor.x || y != previousCursor.y));
    previousCursor = NSMakePoint(x, y);
    previousPrecise = precise;
    previousTime = seconds;
    if (e.scrollingDeltaY) {
        if (precise) {
            float physical = e.scrollingDeltaY * scale;
            kui_input_scroll_gesture(reference, 0, physical / scale, firstMovement);
        } else {
            kui_input_wheel(reference, 0, e.scrollingDeltaY, firstMovement);
        }
        firstMovement = false;
    }
    frame(reference);
    double dy = e.scrollingDeltaY * (precise ? 0.1 : 1);
    SDL_MouseWheelEvent wheel = {.timestamp = (Uint64)(seconds * 1e9),
        .y = precise ? e.scrollingDeltaY * 0.1f : copysign(ceil(fabs(e.deltaY)), e.deltaY)};
    printf("%.6f %gx x=%g precise=%d phase=%lu momentum=%lu GLFW=%g SDL=%g",
           seconds, scale, x, precise, (unsigned long)e.phase, (unsigned long)e.momentumPhase, dy, wheel.y);
    for (int i = 0; i < 2; i++) {
        Pair *p = &hosts[i];
        kui_glfw_cursor(&p->glfw, x, y);
        SDL_MouseMotionEvent cursor = {.x = x, .y = y};
        kui_sdl3_cursor(&p->sdl, &cursor);
        if (dy || (i && down)) {
            if (i) kui_glfw_next_scroll(&p->glfw, precise ? 10 : 0, down);
            kui_glfw_scroll(&p->glfw, 0, dy);
        }
        if (wheel.y || (i && down)) {
            if (i) kui_sdl3_next_scroll(&p->sdl, precise ? 10 : 0, down);
            kui_sdl3_scroll(&p->sdl, &wheel);
        }
        printf("  %s", i ? "hinted" : "bare");
        for (int j = 0; j < 2; j++) {
            KuiCtx *ui = j ? p->sdl.ctx : p->glfw.ctx;
            frame(ui);
            printf(" %g/%g", offset(ui, inner), offset(ui, outer));
        }
    }
    printf("  core %g/%g\n", offset(reference, inner), offset(reference, outer));
    fflush(stdout);
}

static void sample(CGScrollEventUnit unit, int dy, CGScrollPhase phase, CGMomentumScrollPhase glide,
                   float x, float inside, float outside, float bare_outside) {
    CGEventRef event = CGEventCreateScrollWheelEvent(NULL, unit, 1, dy);
    CGEventSetIntegerValueField(event, kCGScrollWheelEventScrollPhase, phase);
    CGEventSetIntegerValueField(event, kCGScrollWheelEventMomentumPhase, glide);
    seconds += 0.01;
    scroll([NSEvent eventWithCGEvent:event], x, 80);
    CFRelease(event);
    check(offset(reference, inner) == inside && offset(reference, outer) == outside, "core scroll travel");
    for (int j = 0; j < 2; j++) {
        KuiCtx *ui = j ? hosts[1].sdl.ctx : hosts[1].glfw.ctx;
        check(offset(ui, inner) == inside && offset(ui, outer) == outside, "hinted scroll travel");
        ui = j ? hosts[0].sdl.ctx : hosts[0].glfw.ctx;
        check(offset(ui, inner) == (initial ? initial : 48) && offset(ui, outer) == bare_outside, "whole-delta fallback");
    }
}

// The mouse reported a fractional line on an isolated notch. SDL Cocoa
// rounds away from zero before the callback. A source hint cannot undo it.
static void fractional_wheel(void) {
    CGEventRef cg = CGEventCreateScrollWheelEvent(NULL, kCGScrollEventUnitLine, 1, 1);
    const float lines = 6554.0f / 65536; // 0.100006 in the captured 16.16 event
    CGEventSetDoubleValueField(cg, kCGScrollWheelEventFixedPtDeltaAxis1, lines);
    NSEvent *event = [NSEvent eventWithCGEvent:cg];
    seconds += 0.5;
    scroll(event, 300, 80);
    float expected = initial - 48 * lines;
    check(fabsf(offset(hosts[0].glfw.ctx, outer) - (initial - 10 * lines)) < 0.001f,
          "a bare fractional GLFW wheel callback looks like a swipe");
    check(fabsf(offset(reference, outer) - expected) < 0.001f &&
          fabsf(offset(hosts[1].glfw.ctx, outer) - expected) < 0.001f,
          "a GLFW wheel hint preserves fractional lines");
    check(offset(hosts[1].sdl.ctx, outer) == initial - 48, "SDL Cocoa rounds a fractional line");

    // A host that pairs AppKit metadata with the SDL event can also keep
    // the original line delta. Feed that value instead of the rounded one.
    KuiSdl3 input = {.ctx = fresh(initial)};
    SDL_MouseMotionEvent cursor = {.x = 300, .y = 80};
    kui_sdl3_cursor(&input, &cursor);
    SDL_MouseWheelEvent wheel = {.timestamp = (Uint64)(seconds * 1e9), .y = event.scrollingDeltaY};
    kui_sdl3_next_scroll(&input, 0, false);
    kui_sdl3_scroll(&input, &wheel);
    check(fabsf(offset(input.ctx, outer) - expected) < 0.001f, "SDL with the original line delta");
    kui_ctx_free(input.ctx);
    CFRelease(cg);
}

@interface Probe : NSView {
    BOOL fromInner, checkHandoff, captured;
    double lastGlide;
}
@end
@implementation Probe
- (BOOL)isFlipped { return YES; }
- (void)drawRect:(NSRect)rect {
    [[NSColor systemTealColor] setFill];
    NSRectFill(NSMakeRect(0, 0, 240, 260));
    [[NSColor systemOrangeColor] setFill];
    NSRectFill(NSMakeRect(240, 0, 240, 260));
}
- (void)restart {
    reset(self.window.backingScaleFactor, 3000);
    fromInner = checkHandoff = captured = NO;
    lastGlide = 0;
    self.window.title = @"Inner (left) → Outer (right)     Click to reset";
    puts("reset 3000/3000");
}
- (void)mouseDown:(NSEvent *)e { [self restart]; }
- (void)scrollWheel:(NSEvent *)e {
    if (scale != self.window.backingScaleFactor) [self restart];
    NSPoint p = [self convertPoint:e.locationInWindow fromView:nil];
    seconds = e.timestamp;
    if (e.momentumPhase && e.scrollingDeltaY) lastGlide = seconds;
    if (e.phase == NSEventPhaseBegan) {
        double gap = seconds - lastGlide;
        checkHandoff = fromInner && p.x >= 240 && lastGlide && gap <= 0.2;
        if (fromInner && p.x >= 240 && lastGlide) {
            printf("crossed %.0f ms since last momentum movement\n", gap * 1000);
            if (!captured && !checkHandoff) self.window.title = @"Try again closer to the divider";
        }
        fromInner = p.x < 240;
        lastGlide = 0;
    }
    float before = offset(reference, outer);
    scroll(e, p.x, p.y);
    if (checkHandoff && e.hasPreciseScrollingDeltas && e.scrollingDeltaY) {
        checkHandoff = NO;
        float after = offset(reference, outer);
        if (after != before && fabsf(offset(hosts[1].glfw.ctx, outer) - after) < 0.01f &&
            fabsf(offset(hosts[1].sdl.ctx, outer) - after) < 0.01f) {
            captured = YES;
            self.window.title = @"Handoff captured     Now try one wheel notch on orange";
            puts("handoff captured");
        }
    }
    if (!e.hasPreciseScrollingDeltas && e.scrollingDeltaY) {
        self.window.title = captured ? @"Handoff and wheel captured" : @"Wheel captured";
    }
    fflush(stdout);
}
@end

int main(int argc, const char **argv) {
    @autoreleasepool {
        if (!abi_ok()) return 1;
        if (argc == 1) {
            for (int i = 1; i <= 2; ++i) {
                reset(i, 0);
                sample(kCGScrollEventUnitPixel, -10, kCGScrollPhaseBegan, 0, 50, 10, 0, 0);
                sample(kCGScrollEventUnitPixel, -10, 0, kCGMomentumScrollPhaseBegin, 300, 20, 0, 48);
                sample(kCGScrollEventUnitPixel, 0, kCGScrollPhaseBegan, 0, 300, 20, 0, 48);
                sample(kCGScrollEventUnitPixel, -10, kCGScrollPhaseChanged, 0, 300, 20, 10, 96);
                seconds += 0.5;
                sample(kCGScrollEventUnitLine, -1, 0, 0, 300, 20, 58, 144);
                // Natural scrolling can send the first notch towards the top.
                reset(i, 96);
                seconds += 0.5;
                sample(kCGScrollEventUnitLine, 1, 0, 0, 300, 96, 48, 48);
                reset(i, 96);
                fractional_wheel();
            }
        } else if (argc == 2 && strcmp(argv[1], "--live") == 0) {
            [NSApplication sharedApplication];
            [NSApp setActivationPolicy:NSApplicationActivationPolicyRegular];
            NSRect r = NSMakeRect(0, 0, 480, 260);
            NSWindow *w = [[NSWindow alloc] initWithContentRect:r
                styleMask:NSWindowStyleMaskTitled | NSWindowStyleMaskClosable
                backing:NSBackingStoreBuffered defer:NO];
            w.releasedWhenClosed = NO;
            w.title = @"Inner (left) → Outer (right)     Click to reset";
            w.contentView = [[Probe alloc] initWithFrame:r];
            [w center];
            [w makeKeyAndOrderFront:nil];
            [NSApp activate];
            [NSNotificationCenter.defaultCenter addObserverForName:NSWindowWillCloseNotification
                object:w queue:nil usingBlock:^(NSNotification *n) { (void)n; [NSApp stop:nil]; }];
            [NSApp run];
        } else {
            fprintf(stderr, "usage: %s [--live]\n", argv[0]);
            return 2;
        }
        reset(0, 0);
        return fails != 0;
    }
}
