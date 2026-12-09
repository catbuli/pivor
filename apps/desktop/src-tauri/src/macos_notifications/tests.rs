use super::*;

#[test]
fn recognizes_an_executable_in_a_macos_app_bundle() {
    let bundle = Path::new("/Applications/Pivor Test – Local.app");
    assert_eq!(
        app_bundle_path(&bundle.join("Contents/MacOS/pivor-desktop")),
        Some(bundle)
    );
}

#[test]
fn rejects_bare_executables_and_incorrect_bundle_layouts() {
    for path in [
        "/project/target/debug/pivor-desktop",
        "/Applications/Pivor/Contents/MacOS/pivor-desktop",
        "/Applications/Pivor.app/Contents/Resources/pivor-desktop",
        "/Applications/Pivor.app/Contents/MacOS/subdir/pivor-desktop",
    ] {
        assert_eq!(app_bundle_path(Path::new(path)), None, "{path}");
    }
}
