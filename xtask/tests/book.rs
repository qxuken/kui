#[cfg(unix)]
#[test]
fn the_books_c_button_compiles() {
    let chapter = include_str!("../../docs/book/src/where-next.md");
    let call = chapter
        .split('`')
        .find(|snippet| snippet.starts_with("kui_button("))
        .expect("the C button example");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("button.c");
    std::fs::write(
        &path,
        format!("#include \"kui.h\"\nvoid example(KuiCtx *ctx, KuiValue *payload) {{ {call}; }}\n"),
    )
    .unwrap();
    let status = std::process::Command::new("cc")
        .args(["-std=c11", "-fsyntax-only", "-I../crates/kui-ffi/include"])
        .arg(path)
        .status()
        .unwrap();
    assert!(status.success(), "could not compile {call}");
}
