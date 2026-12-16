// The icon and the version details of openxclient.exe (what Explorer, Task Manager and the
// properties of the file show). The icon is drawn by installer\icon.ps1.
fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=installer/openxclient.ico");
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let mut res = winresource::WindowsResource::new();
    res.set_icon("installer/openxclient.ico");
    // The versions come from Cargo.toml by themselves.
    res.set("ProductName", "OpenXClient");
    res.set("FileDescription", "OpenXClient"); // Task Manager shows this as the name of the process
    res.set("CompanyName", "OpenXClient contributors");
    res.set("OriginalFilename", "openxclient.exe");
    res.set("InternalName", "openxclient");
    res.set("Comments", "Open web client for the administration of Milestone XProtect");
    res.compile().expect("the icon and version details of the program");
}
