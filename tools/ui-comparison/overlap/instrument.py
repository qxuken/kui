"""Inject deterministic worker delay and pending frame logging into a private copy."""
from pathlib import Path
import sys

root = Path(sys.argv[1]).resolve()
live = Path(__file__).resolve().parents[3]


def inject(relative, marker, replacement):
    p = (root / relative).resolve()
    if not p.is_relative_to(root) or p.is_relative_to(live):
        raise ValueError(f"Place the temporary tree outside {live}")
    code = p.read_text()
    if code.count(marker) != 1 or replacement in code:
        raise ValueError(f"Expected one unmodified marker in {p}")
    p.write_text(code.replace(marker, replacement))


call = "let value = acquire(&worker_layer);"
inject("crates/kui-native/src/acquire.rs", call, call + """
                    std::thread::sleep(std::time::Duration::from_millis(12));""")
invalidate = "self.prepared.set(None);"
inject("crates/kui-native/src/pacer.rs", invalidate,
       """if self.prepared.get().is_some() { eprintln!("invalidated_pending_frame"); }
        """ + invalidate)
example = "tools/ui-comparison/kui/examples/wake.rs"
inject(example, "from_millis(40)", "from_micros(300)")
inject(example, "let now = Instant::now();", "let now = Instant::now();\n        ui.request_frame();")


# Give the host a mutable core while its old quads are waiting for the
# worker. Model an event handler clearing the atlas before the OS redraw.
parked = "if pane.pacer.defer_submit(frame) {"
inject("crates/kui-native/src/gui.rs", parked, parked + """
            static CHECKED: std::sync::Once = std::sync::Once::new();
            CHECKED.call_once(|| {
                let core = pane.core_for_app();
                core.set_subpixel_text(!core.subpixel_text());
                assert!(pane.pacer.resume_prepared().is_none(), "stale atlas submission");
                assert!(pane.pacer.holding(), "lost the worker deadline");
                eprintln!("checked_parked_atlas_edit");
            });""")
