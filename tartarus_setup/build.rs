// Embeds every file under payload/ (filled by installer/build-setup.ps1) into
// the installer exe, as PAYLOAD: &[(relative path, bytes)].
use std::path::{Path, PathBuf};

fn walk(dir: &Path, base: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<_> = std::fs::read_dir(dir).expect("read payload dir").flatten().collect();
    entries.sort_by_key(|e| e.path());
    for e in entries {
        let p = e.path();
        if p.is_dir() {
            walk(&p, base, out);
        } else {
            out.push(p.strip_prefix(base).unwrap().to_path_buf());
        }
    }
}

fn main() {
    let base = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("payload");
    println!("cargo:rerun-if-changed=payload");
    let mut files = Vec::new();
    if base.is_dir() {
        walk(&base, &base, &mut files);
    }
    assert!(
        files.iter().any(|f| f == Path::new("tartarus_driver.exe")),
        "payload/ is empty: build with installer/build-setup.ps1"
    );
    let mut src = String::from("pub static PAYLOAD: &[(&str, &[u8])] = &[\n");
    for f in &files {
        let rel = f.to_string_lossy().replace('/', "\\");
        let abs = base.join(f).to_string_lossy().replace('\\', "/");
        println!("cargo:rerun-if-changed={abs}");
        src.push_str(&format!("    ({rel:?}, include_bytes!({abs:?})),\n"));
    }
    src.push_str("];\n");
    std::fs::write(PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("payload.rs"), src).unwrap();

    let mut res = winresource::WindowsResource::new();
    res.set_icon("assets/app.ico");
    res.set("FileDescription", "Tartarus Pro Driver Setup");
    res.set("ProductName", "Tartarus Pro Driver");
    // Without this, Windows' installer detection sees "Setup" in the file
    // name and runs the whole installer as administrator, so the driver it
    // starts would run elevated too. It installs per user; only the WinUSB
    // step elevates, on its own.
    res.set_manifest(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <trustInfo xmlns="urn:schemas-microsoft-com:asm.v3">
    <security>
      <requestedPrivileges>
        <requestedExecutionLevel level="asInvoker" uiAccess="false"/>
      </requestedPrivileges>
    </security>
  </trustInfo>
  <compatibility xmlns="urn:schemas-microsoft-com:compatibility.v1">
    <application>
      <supportedOS Id="{8e0f7a12-bfb3-4fe8-b9a5-48fd50a15a9a}"/>
    </application>
  </compatibility>
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/pm</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>"#,
    );
    res.compile().expect("failed to embed the icon");
}
