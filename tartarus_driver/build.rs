fn main() {
    // App icon (resource ID 1), used for the exe, shortcuts and the tray icon.
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/app.ico");
    res.set("FileDescription", "Tartarus Pro driver");
    res.compile().expect("failed to embed the app icon");
}
