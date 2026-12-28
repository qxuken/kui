use super::*;
use kui_core::Bound;
use kui_core::schema::{Kind, PROPS, Parsed, PropsOut, Target, apply};

fn zeroed_spec() -> KuiSpec {
    // Zero-initialized is the documented C default.
    unsafe { std::mem::zeroed() }
}

fn zeroed_style() -> KuiTextStyle {
    unsafe { std::mem::zeroed() }
}

fn msg(v: Value) -> *mut KuiValue {
    Box::into_raw(Box::new(KuiValue(v)))
}

/// C reaches the same four presets by name as JSX and Lua, and the
/// fields it fills round-trip back through `spec_of` to the config the
/// core would have built. A preset is a starting point, not a mode: the
/// fields stay writable afterwards.
#[test]
fn a_named_float_preset_round_trips_through_the_struct() {
    for name in kui_core::FLOAT_PRESETS {
        let mut spec = zeroed_spec();
        assert!(kui_spec_float_preset(
            &mut spec,
            KuiStr {
                ptr: name.as_ptr(),
                len: name.len(),
            }
        ));
        assert_eq!(
            spec_of(&spec, NONE, NONE, NONE, NONE).layout.float,
            FloatConfig::preset(name),
            "{name}: the C fields do not rebuild the preset"
        );
    }

    // An unknown name changes nothing, so a typo leaves a node in flow
    // rather than floating it somewhere arbitrary.
    let mut spec = zeroed_spec();
    assert!(!kui_spec_float_preset(
        &mut spec,
        KuiStr {
            ptr: "beneath".as_ptr(),
            len: 7,
        }
    ));
    assert_eq!(spec.float_mode, KUI_FLOAT_NONE);
    assert_eq!(spec_of(&spec, NONE, NONE, NONE, NONE).layout.float, None);
}

#[test]
fn zeroed_structs_are_the_schema_defaults() {
    let out = PropsOut::new();
    assert_eq!(spec_of(&zeroed_spec(), NONE, NONE, NONE, NONE), out.spec);
    assert_eq!(text_style_of(&zeroed_style()), out.style);
}

/// Every role reaches a spec from C, including the ones only a custom
/// editor declares. The row above pins the header's *names* to these
/// codes; this pins the codes to the roles, so the two ends of
/// `KuiSpec.role` cannot agree on a number that means something else
/// by the time it is a `Spec`.
#[test]
fn every_role_round_trips_through_the_c_code() {
    for role in kui_core::Role::ALL {
        let mut spec = zeroed_spec();
        spec.role = role_code(role);
        assert_eq!(
            spec_of(&spec, NONE, NONE, NONE, NONE).access().role,
            Some(role),
            "{}: KUI_ROLE_{} does not arrive as itself",
            role.name(),
            role_code(role),
        );
    }
    // Zero is "unset" and stays the way a plain box is declared, and a
    // code past the end is ignored rather than folded onto a real role.
    assert_eq!(role_of_code(0), None);
    assert_eq!(role_of_code(kui_core::Role::ALL.len() as u32 + 1), None);
}

/// C's `env` is a handful of setters and no reading, so the header's
/// prototypes are the whole of what a host sees of the shape. This holds
/// them to `schema::ENV_FIELDS`'s C column: each setter's parameter list,
/// in order, is exactly the arguments the rows name for it, and every
/// stored fact (a row from `Env`, `SystemEnv`, `WindowEnv` or `AudioEnv`)
/// is written by one of them. An argument added to a prototype, or a
/// field added to the structs and not to a setter, fails here by name.
#[test]
fn the_env_setters_take_exactly_the_documented_fields() {
    use kui_core::schema::ENV_FIELDS;
    let header = include_str!("../include/kui.h");
    let params = |name: &str| -> Vec<String> {
        let decl = format!("void {name}(KuiCtx *ctx,");
        let start = header
            .find(&decl)
            .unwrap_or_else(|| panic!("{name}'s prototype is not in kui.h"));
        let rest = &header[start + decl.len()..];
        rest[..rest.find(");").unwrap()]
            .split(',')
            .map(|a| a.split_whitespace().last().unwrap().to_string())
            .collect()
    };
    for setter in [
        "kui_env_set",
        "kui_env_set_system",
        "kui_env_set_window",
        "kui_env_set_audio",
        "kui_env_set_assistive",
        "kui_env_set_contrast",
        "kui_env_set_always_on_top",
        "kui_env_set_backdrop",
    ] {
        let documented: Vec<String> = ENV_FIELDS
            .iter()
            .filter_map(|f| f.c.strip_prefix(&format!("`{setter}(")))
            .flat_map(|rest| rest[..rest.find(')').unwrap()].split(", "))
            .map(str::to_string)
            .collect();
        assert_eq!(
            params(setter),
            documented,
            "{setter}: the header's parameters and schema::ENV_FIELDS's C column disagree"
        );
    }
    for f in ENV_FIELDS.iter().filter(|f| !f.from.contains('(')) {
        assert!(
            f.c.starts_with("`kui_env_set(")
                || f.c.starts_with("`kui_env_set_system(")
                || f.c.starts_with("`kui_env_set_window(")
                || f.c.starts_with("`kui_env_set_audio(")
                || f.c.starts_with("`kui_env_set_assistive(")
                || f.c.starts_with("`kui_env_set_contrast(")
                || f.c.starts_with("`kui_env_set_always_on_top(")
                || f.c.starts_with("`kui_env_set_backdrop("),
            "{}: a stored env fact C cannot write",
            f.name
        );
    }
}

/// Every `PROPS` row, applied with a sample value through the schema,
/// must be reproducible by setting a `KuiSpec`/`KuiTextStyle` field (or
/// passing a message pointer). The `match` is the C-side mapping; a new
/// row without an arm panics with instructions.
#[test]
fn every_schema_prop_has_a_c_counterpart() {
    const F: f32 = 37.0;
    const C: u32 = 0x11223344;
    for def in PROPS {
        // `opacity` is a 0..=1 slot whose default is the top of the
        // range, so the shared sample would clamp back to it.
        let f = if def.name == "opacity" { 0.5 } else { F };
        let sample = match def.kind {
            Kind::F32 => Parsed::F32(f),
            Kind::Color => Parsed::Color(Color::hex(C)),
            Kind::Flag => Parsed::Flag,
            Kind::Enum(_) => Parsed::Enum(1),
            Kind::Sizing => Parsed::Sizing(Sizing::Percent(0.5)),
            // The form a number cannot stand in for: the C side is the
            // KUI_MIN_FIT sentinel.
            Kind::Min => Parsed::Bound(Bound::Fit),
            Kind::Max => Parsed::Bound(Bound::Px(F)),
            Kind::Msg | Kind::Handler => Parsed::Msg(Value::Int(7)),
            // `buttons` is a list of three names, and a string of none of
            // them claims nothing, which the C bits cannot say (zero is
            // all three): its sample is one of the names.
            Kind::Str if def.name == "buttons" => Parsed::Str("middle".into()),
            // And `scrollMods` of four.
            Kind::Str if def.name == "scrollMods" => Parsed::Str("ctrl".into()),
            Kind::Str => Parsed::Str("name".into()),
            // C names the stock three by index (`KUI_FONT_*`) and an
            // installed family by its handle (`kui_font_add_system`), so
            // its sample is the stock one at index 1.
            Kind::Family => Parsed::Family(kui_core::FontFamily::Serif),
            Kind::Resource => Parsed::Resource(7),
            Kind::Keyframes => Parsed::Keyframes(vec![Keyframe::default().at(0.5).radius(F)]),
            Kind::Enter => Parsed::Enter(Enter::from(-F, 0.0).radius(F)),
            Kind::Gradient => Parsed::Gradient(kui_core::Gradient::angle(
                0.125,
                [
                    kui_core::GradientStop::from(Color::hex(C)),
                    kui_core::GradientStop::from((Color::WHITE, 0.5)),
                ],
            )),
            Kind::Rules => Parsed::Rules(vec![kui_core::Rule::new(kui_core::Cond::Dark, &|s| {
                s.gap(7.0)
            })]),
        };
        let mut expected = PropsOut::new();
        apply(def, sample, &mut expected).unwrap();
        let layout_tag = KuiValue(Value::Int(7));
        let when_list = KuiValue(Value::List(vec![Value::map([
            ("dark", Value::Bool(true)),
            ("gap", Value::Int(7)),
        ])]));

        let stops = [KuiKeyframe {
            set: KUI_KF_AT | KUI_KF_RADIUS,
            at: 0.5,
            width: KuiSizing { tag: 0, value: 0.0 },
            height: KuiSizing { tag: 0, value: 0.0 },
            bg: 0,
            radius: F,
            opacity: 0.0,
            rotate: 0.0,
            scale: 0.0,
            dx: 0.0,
            dy: 0.0,
            scale_x: 0.0,
            scale_y: 0.0,
        }];
        let gradient_stops = [
            KuiGradientStop { color: C, at: -1.0 },
            KuiGradientStop {
                color: 0xffff_ffff,
                at: 0.5,
            },
        ];
        let gradient = KuiGradient {
            kind: KUI_GRADIENT_LINEAR,
            angle: 0.125,
            at_x: 0.0,
            at_y: 0.0,
            stops: gradient_stops.as_ptr(),
            stops_len: 2,
        };
        let mut s = zeroed_spec();
        let mut t = zeroed_style();
        let (mut click, mut drag, mut key, mut hover) = (NONE, NONE, NONE, NONE);
        let pct = KuiSizing { tag: 3, value: 0.5 };
        let name = KuiStr {
            ptr: "name".as_ptr(),
            len: 4,
        };
        match def.name {
            "width" => s.width = pct,
            "height" => s.height = pct,
            "minWidth" => s.min_w = KUI_MIN_FIT,
            "maxWidth" => s.max_w = F,
            "minHeight" => s.min_h = KUI_MIN_FIT,
            "maxHeight" => s.max_h = F,
            "gap" => s.gap = F,
            "crossGap" => s.cross_gap = F,
            "aspectRatio" => s.aspect_ratio = F,
            "wrapChildren" => s.wrap_children = 1,
            "radius" => s.radius = F,
            "radiusTL" => (s.per_corner, s.radius_tl) = (1, F),
            "radiusTR" => (s.per_corner, s.radius_tr) = (1, F),
            "radiusBR" => (s.per_corner, s.radius_br) = (1, F),
            "radiusBL" => (s.per_corner, s.radius_bl) = (1, F),
            // A 0..=1 slot whose default is the top of the range, so
            // the shared sample would clamp back to it.
            "opacity" => (s.opacity_set, s.opacity) = (1, 0.5),
            "shadowColor" => s.shadow_color = C,
            "shadowBlur" => s.shadow_blur = F,
            "shadowX" => s.shadow_x = F,
            "shadowY" => s.shadow_y = F,
            "shadowSpread" => s.shadow_spread = F,
            "mainAlign" => s.main_align = 1,
            "crossAlign" => s.cross_align = 1,
            "center" => (s.main_align, s.cross_align) = (1, 1),
            "bg" => s.bg = C,
            "hoverable" => s.hoverable = 1,
            "animate" => s.animate = 1,
            "pixelSnap" => s.pixel_snap = 1,
            "accent" => s.accent = 1,
            "selectable" => s.selectable = 1,
            "focusRegion" => s.focus_region = 1,
            "scrollbar" => s.scrollbar = KUI_SCROLLBAR_HIDDEN,
            "scrollbarWidth" => s.scrollbar_width = F,
            "scrollbarColor" => s.scrollbar_color = C,
            "scrollbarActiveColor" => s.scrollbar_active_color = C,
            "anchor" => s.anchor = 1,
            "onForceClick" => s.on_force_click = &layout_tag,
            "onScroll" => s.on_scroll = &layout_tag,
            "onDrop" => s.on_drop = &layout_tag,
            "dropBg" => s.drop_bg = C,
            "window" => s.window_role = 2, // KUI_WINDOW_* = schema index + 1
            "transition" => s.transition_ms = F,
            "easing" => s.easing = 1,
            "bounce" => s.bounce = F,
            "slide" => s.slide = 1,
            "keyframes" => (s.keyframes, s.keyframes_len) = (stops.as_ptr(), 1),
            "gradient" => s.gradient = &gradient,
            "enter" => {
                s.enter = KuiEnter {
                    set: KUI_ENTER_OFFSET | KUI_ENTER_RADIUS,
                    dx: -F,
                    dy: 0.0,
                    width: KuiSizing { tag: 0, value: 0.0 },
                    height: KuiSizing { tag: 0, value: 0.0 },
                    bg: 0,
                    radius: F,
                    opacity: 0.0,
                    rotate: 0.0,
                    scale: 0.0,
                    scale_x: 0.0,
                    scale_y: 0.0,
                }
            }
            "exit" => {
                s.exit = KuiEnter {
                    set: KUI_ENTER_OFFSET | KUI_ENTER_RADIUS,
                    dx: -F,
                    dy: 0.0,
                    width: KuiSizing { tag: 0, value: 0.0 },
                    height: KuiSizing { tag: 0, value: 0.0 },
                    bg: 0,
                    radius: F,
                    opacity: 0.0,
                    rotate: 0.0,
                    scale: 0.0,
                    scale_x: 0.0,
                    scale_y: 0.0,
                }
            }
            "repeat" => s.repeat = 1,
            "delay" => s.delay_ms = F,
            "onClick" => click = msg(Value::Int(7)),
            "onDrag" => drag = msg(Value::Int(7)),
            "onKey" => key = msg(Value::Int(7)),
            "keyUp" => s.key_up = 1,
            "modifierKeys" => s.modifier_keys = 1,
            "onHover" => hover = msg(Value::Int(7)),
            "trackLayout" => s.track_layout = 1,
            "onLayout" => s.on_layout = &layout_tag,
            "modal" => s.modal = &layout_tag,
            "onContextMenu" => s.on_context_menu = &layout_tag,
            "cursor" => s.cursor = 2, // KUI_CURSOR_* = schema index + 1
            "hoverBg" => s.hover_bg = C,
            "pressedBg" => s.pressed_bg = C,
            "hoverGroup" => s.hover_group = name,
            "focusable" => s.focusable = 1,
            "keepFocus" => s.keep_focus = 1,
            "keepKeyboard" => s.keep_keyboard = 1,
            "onFocus" => s.on_focus = &layout_tag,
            "rules" => s.rules = C,
            "ruleWidth" => s.rule_w = F,
            "onButton" => s.on_button = &layout_tag,
            "buttons" => s.buttons = KUI_BUTTONS_MIDDLE,
            "overscroll" => s.overscroll = KUI_OVERSCROLL_CONTAIN,
            "hostHit" => s.host_hit = KUI_HOST_HIT_BLOCK,
            "scrollAxes" => s.scroll_axes = KUI_SCROLL_AXES_X,
            "scrollMods" => s.scroll_mods = KUI_KMOD_CTRL,
            "backdropBlur" => s.backdrop_blur = F,
            "rotate" => s.rotate = F,
            "scale" => s.scale = F,
            "scaleX" => s.scale_x = F,
            "scaleY" => s.scale_y = F,
            "pivotX" => (s.pivot_set, s.pivot_x) = (KUI_PIVOT_X, F),
            "pivotY" => (s.pivot_set, s.pivot_y) = (KUI_PIVOT_Y, F),
            "iterations" => s.iterations = F,
            "overSiblings" => s.over_siblings = 1,
            "revealOnHover" => s.reveal_on_hover = 1,
            "floatsInOrder" => s.floats_in_order = 1,
            "initialFocus" => s.initial_focus = 1,
            "disabled" => s.disabled = 1,
            "focusBg" => s.focus_bg = C,
            "focusRing" => s.focus_ring = C,
            "textColor" => s.text_color = C,
            "clickSound" => s.click_sound = 7,
            "hoverSound" => s.hover_sound = 7,
            "role" => s.role = 2, // KUI_ROLE_* = Role::ALL index + 1; ROLES[1] = button
            "label" => s.label = name,
            "description" => s.description = name,
            "checked" => s.checked = 1,
            "mixed" => s.mixed = 1,
            "valueStep" => (s.value_set, s.value_step) = (KUI_VALUE_STEP, F),
            "onChange" => s.on_change = &layout_tag,
            "onSubmit" => s.on_submit = &layout_tag,
            "onCancel" => s.on_cancel = &layout_tag,
            "onBoundary" => s.on_boundary = &layout_tag,
            "onMenu" => s.on_menu = &layout_tag,
            "onSelectionRange" => s.on_selection_range = &layout_tag,
            "onRange" => s.on_range = &layout_tag,
            "onTypeahead" => s.on_typeahead = &layout_tag,
            "onItemKey" => s.on_item_key = &layout_tag,
            "activeIndex" => s.active_index = &layout_tag,
            "essentialMotion" => s.essential_motion = 1,
            "dx" => s.dx = F,
            "dy" => s.dy = F,
            "opensOnPress" => s.opens_on_press = 1,
            "onQuery" => s.on_query = &layout_tag,
            "minColumn" => s.min_column = F,
            "hidden" => s.hidden = 1,
            "when" => s.when = &when_list,
            "multiselectable" => s.multiselectable = 1,
            "selected" => s.selected = 1,
            "expanded" => s.expanded = KUI_EXPANDED_EXPANDED,
            "live" => s.live = KUI_LIVE_POLITE, // the parity index is 1; LIVE[1] = polite
            "valueNow" => (s.value_set, s.value_now) = (KUI_VALUE_NOW, F),
            "valueMin" => (s.value_set, s.value_min) = (KUI_VALUE_MIN, F),
            "valueMax" => (s.value_set, s.value_max) = (KUI_VALUE_MAX, F),
            "valueText" => s.value_text = name,
            "caret" => (s.value_set, s.caret) = (KUI_VALUE_CARET, F as u32),
            "selectionAnchor" => (s.value_set, s.selection_anchor) = (KUI_VALUE_ANCHOR, F as u32),
            "caretSolid" => s.value_set = KUI_VALUE_CARET_SOLID,
            "lineHeight" => t.line_height = F,
            "color" => t.color = C,
            "family" => t.family = 1,
            "font" => t.font = 7,
            "wrap" => t.wrap = 1,
            "maxLines" => t.max_lines = F as u32,
            "ellipsis" => t.ellipsis = 1,
            "features" => t.features = name,
            "underline" => t.decoration |= 1,
            "strikethrough" => t.decoration |= 2,
            "underlineColor" => t.underline_color = C,
            "underlineStyle" => t.underline_style = 1,
            "bold" => t.bold = 1,
            "initialLetter" => t.initial_letter = F as u32,
            other => panic!(
                "schema prop {other:?} has no C counterpart: add a KuiSpec/KuiTextStyle \
                     field (append-only — the struct is ABI), mirror it in include/kui.h, \
                     apply it in spec_of/text_style_of, and map it here"
            ),
        }
        match def.target() {
            Target::Spec => assert_eq!(
                spec_of(&s, click, drag, key, hover),
                expected.spec,
                "{}: C mapping disagrees with the schema",
                def.name
            ),
            Target::Style => assert_eq!(
                text_style_of(&t),
                expected.style,
                "{}: C mapping disagrees with the schema",
                def.name
            ),
        }
    }
}

/// The hand-written composites (dir, pad, border, overflow, float) and
/// the whole struct at once against the Rust builder.
#[test]
fn fully_populated_spec_matches_the_rust_builder() {
    let stops = [
        KuiKeyframe {
            set: KUI_KF_WIDTH | KUI_KF_BG,
            at: 0.0,
            width: KuiSizing { tag: 1, value: 0.0 },
            height: KuiSizing { tag: 0, value: 0.0 },
            bg: 0x11_22_33_ff,
            radius: 0.0,
            opacity: 0.0,
            rotate: 0.0,
            scale: 0.0,
            dx: 0.0,
            dy: 0.0,
            scale_x: 0.0,
            scale_y: 0.0,
        },
        KuiKeyframe {
            set: KUI_KF_AT | KUI_KF_WIDTH | KUI_KF_HEIGHT | KUI_KF_RADIUS,
            at: 0.75,
            width: KuiSizing { tag: 1, value: 1.0 },
            height: KuiSizing { tag: 3, value: 0.5 },
            bg: 0,
            radius: 9.0,
            opacity: 0.0,
            rotate: 0.0,
            scale: 0.0,
            dx: 0.0,
            dy: 0.0,
            scale_x: 0.0,
            scale_y: 0.0,
        },
    ];
    let modal_tag = KuiValue(Value::str("m"));
    let menu_tag = KuiValue(Value::str("cm"));
    let row_index = KuiValue(Value::Int(3));
    let submit_msg = KuiValue(Value::str("sub"));
    let cancel_msg = KuiValue(Value::str("esc"));
    let s = KuiSpec {
        width: KuiSizing { tag: 1, value: 2.0 },
        height: KuiSizing {
            tag: 2,
            value: 120.0,
        },
        min_w: 10.0,
        max_w: 500.0,
        min_h: 5.0,
        max_h: 300.0,
        dir: 1,
        pad_l: 1.0,
        pad_r: 2.0,
        pad_t: 3.0,
        pad_b: 4.0,
        gap: 8.0,
        main_align: 1,
        cross_align: 2,
        bg: 0x14161eff,
        border_color: 0x2a2d3aff,
        border_w: 1.0,
        radius: 6.0,
        overflow: 1 | 2 | 4,
        float_mode: 2,
        float_anchor_x: 2,
        float_anchor_y: 2,
        float_self_x: 2,
        float_self_y: 2,
        float_dx: -8.0,
        float_dy: -8.0,
        float_fit: 1,
        hoverable: 1,
        animate: 1,
        accent: 1,
        selectable: 1,
        on_force_click: &menu_tag,
        focus_region: 1,
        scrollbar: KUI_SCROLLBAR_AUTO,
        scrollbar_width: 8.0,
        scrollbar_color: 0x11223344,
        scrollbar_active_color: 0x55667788,
        anchor: 1,
        on_scroll: &menu_tag,
        on_drop: &menu_tag,
        drop_bg: 0x2b_33_50_ff,
        float_clip: 1,
        aspect_ratio: 1.5,
        mixed: 1,
        value_step: 2.5,
        on_change: &menu_tag,
        pixel_snap: 1,
        window_role: 1,
        transition_ms: 150.0,
        easing: 3,
        slide: 1,
        hover_bg: 0x47_6c_e0_ff,
        pressed_bg: 0x2f_54_c4_ff,
        hover_group: KuiStr {
            ptr: "grp".as_ptr(),
            len: 3,
        },
        per_corner: 1,
        radius_tl: 1.0,
        radius_tr: 2.0,
        radius_br: 3.0,
        radius_bl: 4.0,
        repeat: 2,
        delay_ms: 50.0,
        keyframes: stops.as_ptr(),
        keyframes_len: stops.len(),
        enter: unsafe { std::mem::zeroed() },
        click_sound: 0,
        hover_sound: 0,
        on_layout: std::ptr::null(),
        role: 2,
        label: KuiStr {
            ptr: "lbl".as_ptr(),
            len: 3,
        },
        checked: 1,
        checked_set: 1,
        multiselectable: 1,
        value_set: KUI_VALUE_NOW | KUI_VALUE_MIN | KUI_VALUE_MAX | KUI_VALUE_STEP,
        value_now: 3.0,
        value_min: 0.0,
        value_max: 10.0,
        value_text: KuiStr {
            ptr: "3 of 10".as_ptr(),
            len: 7,
        },
        caret: 0,
        selection_anchor: 0,
        focusable: 1,
        keep_focus: 1,
        on_focus: &menu_tag,
        rules: 0x2b_33_50_ff,
        rule_w: 2.0,
        on_button: &menu_tag,
        buttons: KUI_BUTTONS_SECONDARY | KUI_BUTTONS_MIDDLE,
        overscroll: KUI_OVERSCROLL_CONTAIN,
        scroll_axes: KUI_SCROLL_AXES_Y,
        modifier_keys: 1,
        min_w_size: KuiSizing { tag: 0, value: 0.0 },
        max_w_size: KuiSizing { tag: 0, value: 0.0 },
        min_h_size: KuiSizing { tag: 0, value: 0.0 },
        max_h_size: KuiSizing { tag: 0, value: 0.0 },
        bounce: 0.3,
        gradient: std::ptr::null(),
        scroll_mods: KUI_KMOD_CTRL | KUI_KMOD_SUPER,
        backdrop_blur: 6.0,
        rotate: 0.1,
        scale: 1.2,
        pivot_set: KUI_PIVOT_X | KUI_PIVOT_Y,
        pivot_x: 0.25,
        pivot_y: 0.75,
        iterations: 2.0,
        over_siblings: 1,
        on_submit: &submit_msg,
        on_cancel: &cancel_msg,
        on_boundary: &menu_tag,
        on_menu: &menu_tag,
        on_selection_range: &menu_tag,
        on_range: &menu_tag,
        on_typeahead: &menu_tag,
        on_item_key: &menu_tag,
        active_index: &row_index,
        essential_motion: 1,
        dx: 2.0,
        dy: -1.0,
        opens_on_press: 1,
        min_column: 0.0,
        hidden: 0,
        on_query: std::ptr::null(),
        when: std::ptr::null(),
        reveal_on_hover: 1,
        floats_in_order: 1,
        disabled: 1,
        focus_bg: 0x11_22_33_ff,
        focus_ring: 0x44_55_66_ff,
        text_color: 0x77_88_99_ff,
        float_escape: 1,
        scale_x: 0.5,
        scale_y: 2.0,
        host_hit: KUI_HOST_HIT_PASS,
        track_layout: 1,
        keep_keyboard: 1,
        tooltip: KuiStr {
            ptr: "hint".as_ptr(),
            len: 4,
        },
        description: KuiStr {
            ptr: "desc".as_ptr(),
            len: 4,
        },
        modal: &modal_tag,
        on_context_menu: &menu_tag,
        cursor: 7, // KUI_CURSOR_EW_RESIZE
        selected: 1,
        expanded: KUI_EXPANDED_EXPANDED,
        live: KUI_LIVE_ASSERTIVE,
        key_up: 1,
        opacity_set: 1,
        opacity: 0.4,
        shadow_color: 0x00_00_00_66,
        shadow_blur: 12.0,
        shadow_x: 0.0,
        shadow_y: 4.0,
        shadow_spread: -2.0,
        wrap_children: 1,
        cross_gap: 6.0,
        initial_focus: 1,
        exit: unsafe { std::mem::zeroed() },
    };
    let expected = NodeSpec::row()
        .width(Sizing::Grow(2.0))
        .height(120.0)
        .min_width(10.0)
        .max_width(500.0)
        .min_height(5.0)
        .max_height(300.0)
        .padding(Edges {
            l: 1.0,
            r: 2.0,
            t: 3.0,
            b: 4.0,
        })
        .gap(8.0)
        .wrap()
        .cross_gap(6.0)
        .main_align(Align::Center)
        .cross_align(Align::End)
        .bg(Color::hex(0x14161eff))
        .radii(1.0, 2.0, 3.0, 4.0)
        .border(1.0, Color::hex(0x2a2d3aff))
        .clip()
        .scroll_x()
        .scroll_y()
        .float(
            FloatConfig::viewport()
                .inside(Align::End, Align::End)
                .offset(-8.0, -8.0)
                .fit()
                .escaping(),
        )
        .hoverable()
        .animate()
        .pixel_snap()
        .accent()
        .selectable()
        .on_force_click("cm")
        .on_scroll("cm")
        .on_drop("cm")
        .drop_bg(Color::hex(0x2b3350ff))
        .aspect_ratio(1.5)
        .mixed(true)
        .value_step(2.5)
        .on_change("cm")
        .focus_region()
        .scrollbar(kui_core::ScrollbarMode::Auto)
        .scrollbar_width(8.0)
        .scrollbar_color(Color::hex(0x11223344))
        .scrollbar_active_color(Color::hex(0x55667788))
        .anchor()
        .window_drag()
        .transition(150.0)
        .easing(kui_core::Easing::EaseInOut)
        .bounce(0.3)
        .slide()
        .hover_bg(Color::hex(0x47_6c_e0_ff))
        .pressed_bg(Color::hex(0x2f_54_c4_ff))
        .hover_group("grp")
        .focusable()
        .keep_focus()
        .on_focus("cm")
        .rules(Color::hex(0x2b3350ff))
        .rule_width(2.0)
        .on_button("cm")
        .buttons(kui_core::Buttons::SECONDARY | kui_core::Buttons::MIDDLE)
        .overscroll(kui_core::Overscroll::Contain)
        .scroll_axes(kui_core::ScrollAxes::Y)
        .scroll_mods(kui_core::KeyMods::NONE.with_ctrl().with_super())
        .backdrop_blur(6.0)
        .rotate(0.1)
        .scale(1.2)
        .scale_x(0.5)
        .scale_y(2.0)
        .host_hit(kui_core::HostHit::Pass)
        .track_layout()
        .keep_keyboard()
        .pivot(0.25, 0.75)
        .iterations(2.0)
        .over_siblings()
        .on_submit("sub")
        .on_cancel("esc")
        .on_boundary("cm")
        .on_menu("cm")
        .on_selection_range("cm")
        .on_range("cm")
        .on_typeahead("cm")
        .on_item_key("cm")
        .active_index(3)
        .essential_motion()
        .dx(2.0)
        .dy(-1.0)
        .opens_on_press()
        .reveal_on_hover()
        .floats_in_order()
        .modifier_keys()
        .initial_focus()
        .disabled(true)
        .focus_bg(Color::hex(0x11_22_33_ff))
        .focus_ring(Color::hex(0x44_55_66_ff))
        .text_color(Color::hex(0x77_88_99_ff))
        // `tooltip` sets "hint" and the `description` field overwrites it:
        // the explicit prop wins over the shorthand.
        .description("desc")
        .role(kui_core::Role::Button)
        .label("lbl")
        .checked(true)
        .multiselectable()
        .selected(true)
        .expanded(true)
        .live(kui_core::Live::Assertive)
        .key_up()
        .value_now(3.0)
        .value_min(0.0)
        .value_max(10.0)
        .value_text("3 of 10")
        .opacity(0.4)
        .shadow(kui_core::Shadow {
            color: Color::hex(0x00_00_00_66),
            dx: 0.0,
            dy: 4.0,
            blur: 12.0,
            spread: -2.0,
        })
        .repeat(kui_core::Repeat::Alternate)
        .delay(50.0)
        .keyframes(vec![
            Keyframe::default()
                .width(Sizing::Grow(0.0))
                .bg(Color::hex(0x11_22_33_ff)),
            Keyframe::default()
                .at(0.75)
                .grow_width()
                .height(Sizing::Percent(0.5))
                .radius(9.0),
        ])
        .on_click("c")
        .on_drag("d")
        .on_key("k")
        .on_hover("h")
        .modal("m")
        .on_context_menu("cm")
        .cursor(kui_core::CursorShape::EwResize);
    let got = spec_of(
        &s,
        msg("c".into()),
        msg("d".into()),
        msg("k".into()),
        msg("h".into()),
    );
    assert_eq!(got, expected);
}

/// `KuiMetrics` restates `schema::METRIC_ROLES` the way `KuiTheme` restates
/// the theme's, through `KuiMetrics::of` / `to_core` — which walk the
/// table by name and panic on a name the struct lacks, so a role added in
/// the core reaches C or fails here. The round trip is the check that
/// every field is read and written by its own row.
#[test]
fn metrics_struct_covers_every_role() {
    use crate::types::KuiMetrics;
    let m = kui_core::Metrics::compact().scaled(1.5);
    let c = KuiMetrics::of(&m);
    assert_eq!(c.to_core(), m);
    assert_eq!(
        kui_core::schema::METRIC_ROLES.len(),
        (std::mem::size_of::<KuiMetrics>() - std::mem::size_of::<u32>())
            / std::mem::size_of::<f32>(),
        "a metric role has no KuiMetrics field, or the struct has a field with no role"
    );
    // A change to one field reaches exactly that field.
    for role in kui_core::schema::METRIC_ROLES {
        let mut one = m;
        (role.set)(&mut one, 99.0);
        let c = KuiMetrics::of(&one);
        assert_eq!(c.to_core(), one, "{} does not round-trip", role.name);
    }
}

/// `KuiTheme` restates `schema::THEME_ROLES`, and the header restates
/// `KuiTheme`. This pins the first pair; `abi_parity`'s generated
/// `KUI_FIELD` asserts pin the second, so a role added in the core reaches
/// C or fails here.
#[test]
fn theme_struct_covers_every_role() {
    use crate::types::KuiTheme;
    let t = KuiTheme::default();
    // Every role, in the order the table lists them: the offsets are what
    // a C host reads by name, so the order is part of the contract only in
    // that the header must match — this checks presence, and `abi_parity`
    // checks each field's offset against the header.
    let by_name: &[(&str, u32)] = &[
        ("bg", t.bg),
        ("surface", t.surface),
        ("raised", t.raised),
        ("sunken", t.sunken),
        ("border", t.border),
        ("border_strong", t.border_strong),
        ("fg", t.fg),
        ("muted", t.muted),
        ("faint", t.faint),
        ("accent", t.accent),
        ("accent_hover", t.accent_hover),
        ("accent_pressed", t.accent_pressed),
        ("on_accent", t.on_accent),
        ("accent_soft", t.accent_soft),
        ("selection", t.selection),
        ("focus_ring", t.focus_ring),
        ("hover", t.hover),
        ("pressed", t.pressed),
        ("success", t.success),
        ("warning", t.warning),
        ("danger", t.danger),
        ("scrollbar", t.scrollbar),
        ("scrollbar_active", t.scrollbar_active),
    ];
    let roles = kui_core::schema::THEME_ROLES;
    assert_eq!(
        roles.len(),
        by_name.len(),
        "a theme role has no KuiTheme field"
    );
    for role in roles {
        assert!(
            by_name.iter().any(|(n, _)| *n == role.name),
            "KuiTheme has no field for the {} role",
            role.name
        );
    }
    // And the header declares the struct and the three calls.
    let header = include_str!("../include/kui.h");
    for name in [
        "KuiTheme",
        "KUI_THEME_INIT",
        "kui_theme",
        "kui_theme_set",
        "kui_theme_set_accent",
    ] {
        assert!(header.contains(name), "kui.h never mentions {name}");
    }
    for role in roles {
        assert!(
            header.contains(&format!("uint32_t {};", role.name)),
            "kui.h has no field for the {} role",
            role.name
        );
    }
}

/// The header's prototypes, by name: the first `kui_` word of every
/// uncommented line that starts with a return type and goes on to `(`.
/// The plugin's own exports (`kui_ext_*`) and the header's static
/// inlines (`kui_str_eq`, the message readers and constructors) are not
/// the library's.
fn header_prototypes() -> std::collections::BTreeSet<&'static str> {
    let header = include_str!("../include/kui.h");
    let mut declared = std::collections::BTreeSet::new();
    for line in header.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with('*')
            || trimmed.starts_with("/*")
            || trimmed.starts_with('#')
            || line.starts_with(char::is_whitespace)
        {
            continue;
        }
        let Some(idx) = line.find("kui_") else {
            continue;
        };
        let name = line[idx..]
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))
            .next()
            .unwrap();
        if !line[idx + name.len()..].trim_start().starts_with('(') {
            continue;
        }
        if name.starts_with("kui_ext_") || line.starts_with("static inline") {
            continue;
        }
        declared.insert(name);
    }
    declared
}

/// The verb table's C column, both ways: every name a row
/// spells — in an `Is` cell, or inside an `As` / `No` cell's prose — is a
/// prototype in `kui.h`, and every prototype that is a verb is in a row.
/// What is not a verb is listed here by what it is instead: the elements
/// (`ELEMENTS` pins them), the env setters (`ENV_FIELDS`' C column), the
/// value plumbing, the context and frame mechanics, the plugin's side of
/// slots, and the ABI handshake. A `kui_*` function added without a
/// row — or a row spelling a function the header lost — fails by name.
#[test]
fn the_verb_table_names_every_c_verb_and_nothing_else() {
    use kui_core::schema::{Cell, DOORS};
    let declared = header_prototypes();
    let mut named = std::collections::BTreeSet::new();
    for d in DOORS {
        match d.c {
            Cell::Is(name) => {
                assert!(
                    declared.contains(name),
                    "{}: {name} is not a prototype in kui.h",
                    d.rust
                );
                named.insert(name.to_string());
            }
            Cell::As(text) | Cell::No(text) => {
                for word in text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_')) {
                    if word.starts_with("kui_") && !word.starts_with("kui_ext_") {
                        assert!(
                            declared.contains(word),
                            "{}: {word} (in the cell's prose) is not a prototype in kui.h",
                            d.rust
                        );
                        named.insert(word.to_string());
                    }
                }
            }
        }
    }
    let not_a_verb = |name: &str| {
        // The elements, one constructor (and its `_with` / keyed forms) each.
        const ELEMENTS: &[&str] = &[
            "kui_root",
            "kui_root_with",
            "kui_open",
            "kui_open_with",
            "kui_open_keyed",
            "kui_open_indexed",
            "kui_open_draggable",
            "kui_close",
            "kui_text",
            "kui_rich_text",
            "kui_button",
            "kui_button_with",
            "kui_text_edit",
            "kui_text_edit_placeholder",
            "kui_text_input",
            "kui_text_input_with",
            "kui_select",
            "kui_select_with",
            "kui_checkbox",
            "kui_checkbox_with",
            "kui_radio",
            "kui_radio_with",
            "kui_switch",
            "kui_switch_with",
            "kui_radio_group_open",
            "kui_slider",
            "kui_progress",
            "kui_image",
            "kui_image_with",
            "kui_canvas",
            "kui_canvas_with",
            "kui_fragment",
            "kui_fragment_with",
            "kui_fragment_open",
            "kui_fragment_open_with",
            "kui_line",
            "kui_polyline",
            "kui_polygon",
            "kui_path",
            "kui_path_d",
            "kui_svg",
            "kui_cells",
            "kui_audio",
            "kui_titlebar",
            "kui_titlebar_with",
            "kui_window_buttons",
            "kui_menu_bar",
            "kui_menu_bar_with",
            "kui_menu_bar_standard_menus",
            "kui_latency_graph",
            "kui_latency_hud",
            "kui_tooltip",
            "kui_tooltip_with",
            // `uniform_list` in two halves around the host's own loop
            // (backlog F280): the element form a binding without
            // closures needs, its rows `kui_open_indexed`'s.
            "kui_list_begin",
            "kui_list_row",
            "kui_list_end",
            // `kui_memo` by a data index (backlog F285): the memo door's
            // row names both, as `open_indexed` is `open`'s.
            "kui_memo_indexed",
            "kui_child_key",
            "kui_row_count",
            "kui_set_key_focus",
            "kui_spec_float_preset",
        ];
        // The plugin's side of a component instance (ADR 0067).
        const PLUGIN: &[&str] = &[
            "kui_instance_name",
            "kui_instance_namespace",
            "kui_instance_params",
            "kui_instance_slot",
        ];
        // The context, the frame and the handshake.
        const MECHANICS: &[&str] = &[
            "kui_ctx_new",
            "kui_ctx_free",
            "kui_ctx_window",
            // The env's backdrop, read back: a reading, as the window id is.
            "kui_ctx_backdrop",
            "kui_ctx_extension_error",
            "kui_tokens_dtcg_error",
            "kui_frame_begin",
            "kui_frame_finish",
            "kui_abi_version",
            "kui_run",
            "kui_run_with",
            // The platform's accessibility bridge on a host's own window
            // (backlog F269): plumbing a host does once, as kui_run is,
            // and no verb a view or a driver has. Rust's is
            // `kui_access::HostBridge`; Node has no host path to need it.
            "kui_access_attach",
            "kui_access_window_state",
            "kui_access_set_waker",
            "kui_access_detach",
            // What frees the decoder's pixels: C's half of a Rust `Vec`
            // going out of scope, so no verb.
            "kui_pixels_free",
            // An animation encoder dropped unwritten: C's half of a Rust
            // `AnimationEncoder` going out of scope, likewise.
            "kui_animation_encoder_free",
            // Drop glue for the immutable values created by the canvas verbs.
            "kui_drawing_free",
            "kui_sprite_buffer_free",
            "kui_vertex_shader_free",
        ];
        name.starts_with("kui_value_")
            // Map constructors, formerly header-only (backlog F283):
            // data, as the `kui_value_*` constructors are, not UI verbs.
            || matches!(name, "kui_msg" | "kui_msg_int")
            // A channel's builder and readers make and read data, as
            // `kui_value_*` do; the verb is `Channel::table` (ADR 0065).
            || name.starts_with("kui_channel_")
            // A size expression's builders make values, as `kui_value_*`
            // do; the rows they fill are `width` and the clamps.
            || name.starts_with("kui_size_")
            || name.starts_with("kui_env_set")
            || name.starts_with("kui_input_")
            || name == "kui_access_runs"
            || ELEMENTS.contains(&name)
            || PLUGIN.contains(&name)
            || MECHANICS.contains(&name)
    };
    let unrowed: Vec<&str> = declared
        .iter()
        .copied()
        .filter(|n| !named.contains(*n) && !not_a_verb(n))
        .collect();
    assert!(
        unrowed.is_empty(),
        "prototypes in kui.h with no row in schema::DOORS (a verb needs a row with its other cells; \
         what is not a verb is listed in this test): {unrowed:?}"
    );
}
