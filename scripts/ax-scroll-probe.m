// F274. Exercise the real AppKit adapter on a detached NSView. No window,
// event loop or permission to inspect another process is required.
//
// cargo build --locked -p kui-ffi
// clang -fobjc-arc -framework AppKit -Icrates/kui-ffi/include scripts/ax-scroll-probe.m \
//   -Ltarget/debug -lkui_ffi -Wl,-rpath,"$PWD/target/debug" -o target/ax-scroll-probe
// target/ax-scroll-probe --require-scroll-area

#import <AppKit/AppKit.h>
#import <objc/message.h>
#include <math.h>
#include <stdio.h>
#include <string.h>
#include "kui.h"

static uint64_t draw(KuiCtx *ui, bool horizontal) {
    kui_frame_begin(ui, 320, 200, 1);
    KuiSpec scroll = {.width = {KUI_FIXED, horizontal ? 72 : 240},
                      .height = {KUI_FIXED, horizontal ? 48 : 72},
                      .dir = horizontal ? KUI_ROW : KUI_COLUMN,
                      .overflow = horizontal ? KUI_SCROLL_X : KUI_SCROLL_Y,
                      .label = KUI_STR("Results")};
    uint64_t key = kui_open(ui, &scroll, NULL);
    for (int i = 1; i <= 6; ++i) {
        char title[32];
        snprintf(title, sizeof title, "Result %d", i);
        KuiSpec item = {.width = {KUI_FIXED, horizontal ? 32 : 200}, .height = {KUI_FIXED, 32},
                        .role = KUI_ROLE_BUTTON, .label = KUI_STR(title)};
        kui_open(ui, &item, kui_value_str(KUI_STR(title)));
        kui_close(ui);
    }
    kui_close(ui);
    kui_frame_finish(ui);
    return key;
}

static bool offset(KuiCtx *ui, bool horizontal, float expected) {
    uint64_t key = draw(ui, horizontal);
    float x, y;
    kui_scroll_offset(ui, key, &x, &y);
    return fabsf((horizontal ? x : y) - expected) < 0.01f && (horizontal ? y : x) == 0;
}

static bool perform(id scroll, NSString *name) {
    for (NSAccessibilityCustomAction *action in [scroll accessibilityCustomActions]) {
        if (![action.name isEqualToString:name]) continue;
        id target = action.target;
        if (target != scroll || ![target respondsToSelector:action.selector]) return false;
        // Invoke the target and selector that AppKit received, like a client
        // choosing an entry in VoiceOver's Actions menu.
        return ((BOOL (*)(id, SEL))objc_msgSend)(target, action.selector);
    }
    return false;
}

static int probe(KuiCtx *ui, NSView *view, bool require_area, bool horizontal) {
    (void)[view accessibilityChildren];
    uint64_t key = draw(ui, horizontal);
    KuiAccessNode nodes[16];
    size_t count = kui_access_tree(ui, nodes, 16);
    bool scroller = false;
    uint64_t last_key = 0;
    uint32_t directions = horizontal ? KUI_ACCESS_SCROLL_LEFT | KUI_ACCESS_SCROLL_RIGHT
                                     : KUI_ACCESS_SCROLL_UP | KUI_ACCESS_SCROLL_DOWN;
    for (size_t i = 0; i < count && i < 16; ++i) {
        if (nodes[i].parent == key && nodes[i].role == KUI_ROLE_BUTTON) last_key = nodes[i].key;
        if (nodes[i].key == key && nodes[i].role == KUI_ROLE_SCROLL_VIEW &&
            (nodes[i].actions & directions) == directions &&
            (horizontal ? nodes[i].scroll_max_x : nodes[i].scroll_max_y) == 120)
            scroller = true;
    }
    if (!scroller) {
        fprintf(stderr, "Expected a kui scroll view with a 120 px range and both actions\n");
        return 1;
    }

    id root = [view accessibilityChildren].firstObject;
    id scroll = [[root accessibilityChildren] firstObject];
    if (![[scroll accessibilityTitle] isEqualToString:@"Results"]) {
        fprintf(stderr, "Missing Results in the native tree\n");
        return 1;
    }
    NSString *role = [scroll accessibilityRole] ?: @"(missing)";
    printf("Results: %s (%s)\n", role.UTF8String, horizontal ? "horizontal" : "vertical");
    NSArray *children = [scroll accessibilityChildren];
    if (children.count != 6) return 1;
    for (NSUInteger i = 0; i < children.count; ++i) {
        id child = children[i];
        NSString *name = [NSString stringWithFormat:@"Result %lu", i + 1];
        if (![[child accessibilityRole] isEqualToString:NSAccessibilityButtonRole] ||
            ![[child accessibilityTitle] isEqualToString:name]) {
            fprintf(stderr, "Missing or reordered %s\n", name.UTF8String);
            return 1;
        }
    }
    if ([role isEqualToString:NSAccessibilityScrollAreaRole]) {
        NSString *description = [scroll accessibilityRoleDescription];
        if (!description.length ||
            ![description isEqualToString:NSAccessibilityRoleDescription(role, nil)]) {
            fprintf(stderr, "Missing the system's localized scroll area description\n");
            return 1;
        }
        printf("AppKit role description: %s\n", description.UTF8String);
        if (![scroll isAccessibilitySelectorAllowed:@selector(accessibilityContents)] ||
            ![[scroll accessibilityContents] isEqualToArray:children] ||
            ![scroll isAccessibilitySelectorAllowed:@selector(accessibilityCustomActions)] ||
            [[scroll accessibilityCustomActions] count] != 2 ||
            [children.firstObject isAccessibilitySelectorAllowed:@selector(accessibilityCustomActions)]) {
            fprintf(stderr, "Expected six contents and two custom actions on the scroll area only\n");
            return 1;
        }
        NSString *forward = horizontal ? @"Scroll Right" : @"Scroll Down";
        NSString *back = horizontal ? @"Scroll Left" : @"Scroll Up";
        if (!perform(scroll, forward) || !offset(ui, horizontal, 57.6f) ||
            !perform(scroll, back) || !offset(ui, horizontal, 0)) {
            fprintf(stderr, "Directional actions did not scroll one 80%% page and back\n");
            return 1;
        }
        printf("%s and %s: 0 -> 57.6 -> 0 px\n", forward.UTF8String, back.UTF8String);
    } else {
        fprintf(stderr, "F274: observed %s, expected AXScrollArea\n", role.UTF8String);
        if (require_area || ![role isEqualToString:NSAccessibilityUnknownRole]) return 1;
    }
    // AccessKit uses the legacy selector for AXScrollToVisible.
#pragma clang diagnostic push
#pragma clang diagnostic ignored "-Wdeprecated-declarations"
    id last = children.lastObject;
    if (![[last accessibilityActionNames] containsObject:@"AXScrollToVisible"]) return 1;
    [last accessibilityPerformAction:@"AXScrollToVisible"];
#pragma clang diagnostic pop
    if (!offset(ui, horizontal, 120) || ![[scroll accessibilityChildren] isEqualToArray:children]) {
        fprintf(stderr, "Result 6 reveal or child identity failed\n");
        return 1;
    }
    [last setAccessibilityFocused:YES];
    draw(ui, horizontal);
    if (!last_key || kui_focused(ui) != last_key) {
        fprintf(stderr, "Could not focus Result 6 through AppKit\n");
        return 1;
    }
    puts("Six buttons reachable. Revealed Result 6 at 120 px and focused it.");
    return 0;
}

int main(int argc, const char **argv) {
    @autoreleasepool {
        bool require_area = argc == 2 && strcmp(argv[1], "--require-scroll-area") == 0;
        if (argc > 1 && !require_area) {
            fprintf(stderr, "usage: %s [--require-scroll-area]\n", argv[0]);
            return 2;
        }
        if (kui_abi_version() != KUI_ABI_VERSION) {
            fprintf(stderr, "Rebuild kui-ffi to match kui.h\n");
            return 2;
        }
        for (int axis = 0; axis < 2; ++axis) {
            NSView *view = [[NSView alloc] initWithFrame:NSMakeRect(0, 0, 320, 200)];
            KuiCtx *ui = kui_ctx_new();
            if (!kui_access_attach(ui, (__bridge void *)view)) {
                fprintf(stderr, "Could not attach the bridge. Check the access feature.\n");
                kui_ctx_free(ui);
                return 2;
            }
            int result = probe(ui, view, require_area, axis == 1);
            kui_access_detach(ui);
            kui_ctx_free(ui);
            if (result) return result;
        }
        return 0;
    }
}
