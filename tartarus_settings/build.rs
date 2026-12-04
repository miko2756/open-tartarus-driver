fn main() {
    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/app.ico");
    res.set("FileDescription", "Tartarus Pro Settings");
    res.set("ProductName", "Tartarus Pro Settings");
    res.compile().expect("failed to embed the app icon");
}
