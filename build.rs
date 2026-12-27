fn main() {
    println!("cargo:rerun-if-changed=assets/icon.ico");
    #[cfg(windows)]
    winresource::WindowsResource::new()
        .set_icon("assets/icon.ico")
        .set("ProductName", "Playlist Transfer")
        .set("FileDescription", "Playlist Transfer")
        .compile()
        .expect("could not embed the app icon");
}
