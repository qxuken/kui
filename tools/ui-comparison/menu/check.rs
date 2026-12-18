// Appended to macos_menu.rs by check.sh to exercise the implementation on
// the main thread without exposing any runner internals in the public API.
pub struct Waker;
impl Waker {
    fn wake(&self) {}
}

fn main() {
    let mtm = MainThreadMarker::new().unwrap();
    let app = NSApplication::sharedApplication(mtm);
    app.finishLaunching();
    let initial = NSMenu::new(mtm);
    let application = NSMenu::new(mtm);
    let services = NSMenu::new(mtm);
    application.addItem(&titled_head(mtm, "Services", &services));
    let head = titled_head(mtm, "App", &application);
    initial.addItem(&head);
    app.setServicesMenu(Some(&services));
    app.setMainMenu(Some(&initial));

    let menus = MacMenuBar::new().unwrap();
    let tools = kui_core::BarMenu::new("Tools", vec![MenuItem::new("Run")]);
    let custom = MenuBar::new(vec![
        kui_core::BarMenu::new("App", vec![MenuItem::role(MenuRole::Quit)]),
        tools.clone(),
    ]);
    let extra = MenuBar::new(vec![tools]).standard_menus(true);
    let default = MenuBar::default();
    // The OS chooses which visible and hidden system shortcuts to add.
    let shortcuts = |menu: &NSMenu| {
        (0..menu.numberOfItems())
            .filter_map(|i| {
                let item = menu.itemAtIndex(i)?;
                let action = item.action()?;
                (action == sel!(startDictation:) || action == sel!(orderFrontCharacterPalette:))
                    .then(|| {
                        (
                            action,
                            item.keyEquivalent().to_string(),
                            item.keyEquivalentModifierMask(),
                            item.isHidden(),
                        )
                    })
            })
            .collect::<Vec<_>>()
    };
    let check_head = |root: &NSMenu| {
        assert!(std::ptr::eq(&*root.itemAtIndex(0).unwrap(), &*head));
        assert!(std::ptr::eq(&*app.servicesMenu().unwrap(), &*services));
    };
    menus.apply(&custom);
    assert!(menus.standard.get().is_none());
    assert!(app.windowsMenu().is_none());
    let current = app.mainMenu().unwrap();
    current
        .itemAtIndex(1)
        .unwrap()
        .submenu()
        .unwrap()
        .performActionForItemAtIndex(0);
    assert_eq!(menus.take_chosen(), Some(BarPick::Item(1, vec![0])));

    menus.apply(&extra);
    assert!(menus.standard.get().is_none());
    let current = app.mainMenu().unwrap();
    check_head(&current);
    assert_eq!(current.indexOfItemWithTitle(ns_string!("Tools")), 2);
    assert!(app.windowsMenu().is_some());
    let system_rows = shortcuts(&current.itemAtIndex(1).unwrap().submenu().unwrap());
    println!("AppKit text actions: {system_rows:?}");

    menus.apply(&default);
    let standard = menus.standard.get().unwrap();
    check_head(&standard.root);
    let edit = &standard.edit.0;
    let rows = edit.numberOfItems();
    assert!(rows >= standard.edit.1);
    assert_eq!(shortcuts(edit), system_rows);
    menus.set_edit_state(EditState {
        copy: true,
        ..Default::default()
    });
    let copy = edit.indexOfItemWithTitle(ns_string!("Copy"));
    assert_eq!(
        edit.itemAtIndex(copy).unwrap().keyEquivalent().to_string(),
        "c"
    );
    edit.performActionForItemAtIndex(copy);
    assert_eq!(
        menus.take_chosen(),
        Some(BarPick::Chord(EditChord {
            letter: 'c',
            shift: false
        }))
    );

    for declaration in [&extra, &custom].into_iter().cycle().take(100) {
        menus.apply(declaration);
        menus.apply(&default);
        let current = app.mainMenu().unwrap();
        check_head(&current);
        assert!(std::ptr::eq(&*current, &*standard.root));
        assert!(std::ptr::eq(
            &*app.windowsMenu().unwrap(),
            &*standard.window
        ));
        assert_eq!(edit.numberOfItems(), rows);
        assert_eq!(shortcuts(edit), system_rows);
    }
    println!(
        "Verified 100 menu restores, including Services and Copy."
    );
}
